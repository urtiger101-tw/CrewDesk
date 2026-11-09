//! Read files or images on the attached client's desktop and paste local paths.
use anyhow::{Result, anyhow};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use std::path::PathBuf;

/// Some(true) is the dedicated image shortcut; Some(false) is ordinary Ctrl+V.
/// Text-only Ctrl+V must keep reaching the pane unchanged.
pub(crate) fn image_shortcut(event: &Event) -> Option<bool> {
    let Event::Key(key) = event else { return None };
    if key.kind == KeyEventKind::Release || key.code != KeyCode::Char('v') {
        return None;
    }
    match key.modifiers {
        KeyModifiers::CONTROL if cfg!(windows) => Some(false),
        modifiers if modifiers == KeyModifiers::CONTROL | KeyModifiers::ALT => Some(true),
        _ => None,
    }
}

/// Whether the clipboard currently offers an image. A native format query: it neither
/// opens nor changes the clipboard, so ordinary text paste stays fast.
#[cfg(windows)]
pub(crate) fn image_available() -> bool {
    use windows_sys::Win32::System::{
        DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW},
        Ole::{CF_BITMAP, CF_DIB, CF_DIBV5},
    };
    // SAFETY: the PNG name is a valid, NUL-terminated UTF-16 constant for the call;
    // availability queries take scalar format IDs and transfer no ownership.
    unsafe {
        let png = RegisterClipboardFormatW([80, 78, 71, 0].as_ptr());
        (png != 0 && IsClipboardFormatAvailable(png) != 0)
            || IsClipboardFormatAvailable(u32::from(CF_DIBV5)) != 0
            || IsClipboardFormatAvailable(u32::from(CF_DIB)) != 0
            || IsClipboardFormatAvailable(u32::from(CF_BITMAP)) != 0
    }
}

#[cfg(not(windows))]
pub(crate) fn image_available() -> bool {
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipboardKind {
    Text,
    Image,
    Files,
}

/// Query formats without opening the clipboard. Match the reader's file precedence.
pub(crate) fn paste_kind() -> ClipboardKind {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::{DataExchange::IsClipboardFormatAvailable, Ole::CF_HDROP};
        // SAFETY: the format query accepts a scalar ID and transfers no ownership.
        if unsafe { IsClipboardFormatAvailable(u32::from(CF_HDROP)) } != 0 {
            return ClipboardKind::Files;
        }
    }
    if image_available() {
        ClipboardKind::Image
    } else {
        ClipboardKind::Text
    }
}

pub(crate) fn read_paths() -> Result<Option<Vec<PathBuf>>> {
    #[cfg(windows)]
    if let Some(bytes) = read_format(u32::from(windows_sys::Win32::System::Ole::CF_HDROP))? {
        let paths = decode_dropfiles(&bytes)?;
        if !paths.is_empty() {
            return Ok(Some(paths));
        }
    }
    read_image().map(|path| path.map(|path| vec![path]))
}

#[cfg(windows)]
fn read_format(format: u32) -> Result<Option<Vec<u8>>> {
    use anyhow::Context;
    use windows_sys::Win32::System::{
        DataExchange::{
            CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
        },
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    };
    // SAFETY: availability queries take scalar IDs. While the clipboard is open,
    // its HGLOBAL remains owned by the clipboard; copy only the GlobalSize-bounded
    // slice, then unlock and close on all result paths. Never free its handle.
    unsafe {
        if format == 0 || IsClipboardFormatAvailable(format) == 0 {
            return Ok(None);
        }
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err(std::io::Error::last_os_error()).context("open clipboard");
        }
        let result = (|| -> Result<Option<Vec<u8>>> {
            if IsClipboardFormatAvailable(format) == 0 {
                return Ok(None);
            }
            let handle = GetClipboardData(format);
            if handle.is_null() {
                return Err(std::io::Error::last_os_error()).context("read clipboard data");
            }
            let size = GlobalSize(handle);
            if size == 0 || size > isize::MAX as usize {
                return Err(anyhow!("invalid clipboard data size"));
            }
            let pointer = GlobalLock(handle);
            if pointer.is_null() {
                return Err(std::io::Error::last_os_error()).context("lock clipboard data");
            }
            let bytes = std::slice::from_raw_parts(pointer.cast::<u8>(), size).to_vec();
            GlobalUnlock(handle);
            Ok(Some(bytes))
        })();
        CloseClipboard();
        result
    }
}

#[cfg(windows)]
fn decode_dropfiles(bytes: &[u8]) -> Result<Vec<PathBuf>> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
    if bytes.len() < 20 {
        return Err(anyhow!("truncated clipboard DROPFILES header"));
    }
    let offset = u32::from_le_bytes(bytes[0..4].try_into()?) as usize;
    if offset < 20 || offset > bytes.len() {
        return Err(anyhow!("invalid clipboard DROPFILES offset"));
    }
    let wide = u32::from_le_bytes(bytes[16..20].try_into()?) != 0;
    let data = &bytes[offset..];
    let names: Vec<u16> = if wide {
        data.chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect()
    } else {
        let length = i32::try_from(data.len())?;
        // SAFETY: the input and output lengths describe their owned slices. ANSI
        // DROPFILES uses the current Windows code page, not UTF-8.
        unsafe {
            let count =
                MultiByteToWideChar(CP_ACP, 0, data.as_ptr(), length, std::ptr::null_mut(), 0);
            if count == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let mut names = vec![0; count as usize];
            if MultiByteToWideChar(CP_ACP, 0, data.as_ptr(), length, names.as_mut_ptr(), count) == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            names
        }
    };
    let end = names
        .windows(2)
        .position(|pair| pair == [0, 0])
        .ok_or_else(|| anyhow!("unterminated clipboard file list"))?;
    Ok(names[..end]
        .split(|unit| *unit == 0)
        .filter(|name| !name.is_empty())
        .map(|name| PathBuf::from(OsString::from_wide(name)))
        .collect())
}

/// CF_DIBV5 is a packed DIB: add the file header that System.Drawing expects.
#[cfg(windows)]
fn dibv5_bitmap(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() < 124 || u32::from_le_bytes(bytes[0..4].try_into()?) != 124 {
        return Err(anyhow!("invalid clipboard DIBV5 header"));
    }
    let bits = u16::from_le_bytes(bytes[14..16].try_into()?);
    let colors = u32::from_le_bytes(bytes[32..36].try_into()?);
    let colors = if colors == 0 && matches!(bits, 1 | 4 | 8) {
        1_u32 << bits
    } else {
        colors
    };
    let pixel_offset = 124_u32
        .checked_add(
            colors
                .checked_mul(4)
                .ok_or_else(|| anyhow!("DIBV5 palette too large"))?,
        )
        .ok_or_else(|| anyhow!("DIBV5 pixel offset too large"))?;
    if pixel_offset as usize >= bytes.len() {
        return Err(anyhow!("truncated clipboard DIBV5 pixels"));
    }
    let size = u32::try_from(bytes.len())?
        .checked_add(14)
        .ok_or_else(|| anyhow!("DIBV5 bitmap too large"))?;
    let mut bitmap = Vec::with_capacity(size as usize);
    bitmap.extend_from_slice(b"BM");
    bitmap.extend_from_slice(&size.to_le_bytes());
    bitmap.extend_from_slice(&[0; 4]);
    bitmap.extend_from_slice(&(pixel_offset + 14).to_le_bytes());
    bitmap.extend_from_slice(bytes);
    Ok(bitmap)
}

#[cfg(windows)]
pub(crate) fn read_image() -> Result<Option<PathBuf>> {
    use anyhow::Context;
    use windows_sys::Win32::System::{DataExchange::RegisterClipboardFormatW, Ole::CF_DIBV5};
    if !image_available() {
        return Ok(None);
    }
    let directory = crate::brand::paths()?.clipboard.clone();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let path = directory.join(format!("clipboard-{stamp}-{}.png", std::process::id()));
    // SAFETY: the PNG format name is NUL-terminated UTF-16 and outlives the call.
    let png = unsafe { RegisterClipboardFormatW([80, 78, 71, 0].as_ptr()) };
    if let Some(bytes) = read_format(png)? {
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(anyhow!("clipboard PNG format does not contain a PNG image"));
        }
        std::fs::create_dir_all(&directory).context("create clipboard image directory")?;
        std::fs::write(&path, bytes).context("save clipboard PNG")?;
        return Ok(Some(path));
    }
    let bitmap = read_format(u32::from(CF_DIBV5))?
        .map(|bytes| dibv5_bitmap(&bytes))
        .transpose()?;
    save_windows_image(&path, bitmap.as_deref()).map(|saved| saved.then_some(path))
}

#[cfg(windows)]
fn save_windows_image(path: &std::path::Path, bitmap: Option<&[u8]>) -> Result<bool> {
    use anyhow::Context;
    use std::{io::Write, os::windows::process::CommandExt};
    let powershell = PathBuf::from(
        std::env::var_os("SystemRoot")
            .ok_or_else(|| anyhow!("Windows system directory is unavailable"))?,
    )
    .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    // Use Windows' installed STA clipboard/PNG support without another runtime package.
    // DIBV5 bytes travel on stdin and PNG bytes return on stdout. Rust owns the
    // destination path because GDI+ rejects Windows verbatim/long-path names.
    let script = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$stream = $null
if ($env:CREWDESK_CLIPBOARD_BITMAP -eq '1') {
    $stream = [IO.MemoryStream]::new()
    [Console]::OpenStandardInput().CopyTo($stream)
    $stream.Position = 0
    $image = [Drawing.Image]::FromStream($stream)
} else {
    $image = [System.Windows.Forms.Clipboard]::GetImage()
}
if ($null -eq $image) { exit 3 }
$png = [IO.MemoryStream]::new()
$image.Save($png, [System.Drawing.Imaging.ImageFormat]::Png)
$png.WriteTo([Console]::OpenStandardOutput())
$png.Dispose()
$image.Dispose()
if ($null -ne $stream) { $stream.Dispose() }
"#;
    let mut command = std::process::Command::new(powershell);
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            script,
        ])
        .env(
            "CREWDESK_CLIPBOARD_BITMAP",
            if bitmap.is_some() { "1" } else { "0" },
        )
        .stdin(if bitmap.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    crate::brand::configure_child(&mut command)?;
    let mut child = command
        .spawn()
        .context("read clipboard image with Windows PowerShell")?;
    let write_result = if let Some(bitmap) = bitmap {
        child
            .stdin
            .take()
            .context("open image decoder input")?
            .write_all(bitmap)
    } else {
        Ok(())
    };
    let output = child
        .wait_with_output()
        .context("wait for Windows image decoder")?;
    write_result.context("send clipboard DIBV5 to Windows image decoder")?;
    match output.status.code() {
        Some(0) => {
            if !output.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err(anyhow!("Windows image decoder did not return a PNG image"));
            }
            let directory = path.parent().context("clipboard image has no directory")?;
            std::fs::create_dir_all(directory).context("create clipboard image directory")?;
            std::fs::write(path, output.stdout).context("save clipboard PNG")?;
            Ok(true)
        }
        Some(3) => Ok(false), // clipboard changed between the availability check and read
        _ => Err(anyhow!(
            "Windows clipboard image save failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

#[cfg(not(windows))]
pub(crate) fn read_image() -> Result<Option<PathBuf>> {
    Err(anyhow!(
        "clipboard image paste is currently supported on Windows only"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEvent;

    #[test]
    fn shortcut_preserves_normal_paste_events_and_other_keys() {
        assert_eq!(image_shortcut(&Event::Paste("hello".into())), None);
        assert_eq!(
            image_shortcut(&Event::Key(KeyEvent::new(
                KeyCode::Char('v'),
                KeyModifiers::NONE
            ))),
            None
        );
        assert_eq!(
            image_shortcut(&Event::Key(KeyEvent::new(
                KeyCode::Char('v'),
                KeyModifiers::CONTROL
            ))),
            cfg!(windows).then_some(false)
        );
        assert_eq!(
            image_shortcut(&Event::Key(KeyEvent::new(
                KeyCode::Char('v'),
                KeyModifiers::CONTROL | KeyModifiers::ALT
            ))),
            Some(true)
        );
        assert_eq!(
            image_shortcut(&Event::Key(KeyEvent::new_with_kind(
                KeyCode::Char('v'),
                KeyModifiers::CONTROL,
                KeyEventKind::Release
            ))),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn dropfiles_decodes_unicode_multiple_paths_and_ansi() {
        let mut bytes = vec![0_u8; 24];
        bytes[..4].copy_from_slice(&24_u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&1_u32.to_le_bytes());
        for unit in "D:\\圖片\\截圖 一.png\0\\\\server\\share\\two.png\0\0".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        // GlobalSize may include allocator padding after the terminating list.
        bytes.extend_from_slice(&[0xCC; 7]);
        assert_eq!(
            decode_dropfiles(&bytes).unwrap(),
            [
                PathBuf::from("D:\\圖片\\截圖 一.png"),
                PathBuf::from("\\\\server\\share\\two.png")
            ]
        );
        let mut ansi = vec![0_u8; 20];
        ansi[..4].copy_from_slice(&20_u32.to_le_bytes());
        ansi.extend_from_slice(b"C:\\one file.txt\0D:\\two.png\0\0");
        assert_eq!(
            decode_dropfiles(&ansi).unwrap(),
            [
                PathBuf::from("C:\\one file.txt"),
                PathBuf::from("D:\\two.png")
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn dropfiles_rejects_truncated_header_offsets_and_missing_terminator() {
        assert!(decode_dropfiles(&[0; 19]).is_err());
        for offset in [0_u32, 19, 25, u32::MAX] {
            let mut bytes = vec![0_u8; 24];
            bytes[..4].copy_from_slice(&offset.to_le_bytes());
            assert!(decode_dropfiles(&bytes).is_err(), "offset={offset}");
        }
        let mut bytes = vec![0_u8; 20];
        bytes[..4].copy_from_slice(&20_u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&1_u32.to_le_bytes());
        for unit in "D:\\one.png\0".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert!(decode_dropfiles(&bytes).is_err());
        bytes.extend_from_slice(&[0, 0]);
        assert_eq!(
            decode_dropfiles(&bytes).unwrap(),
            [PathBuf::from("D:\\one.png")]
        );
        assert!(decode_dropfiles(&bytes[..24]).is_err());
    }

    #[cfg(windows)]
    fn dibv5_fixture(top_down: bool) -> Vec<u8> {
        let mut bytes = vec![0_u8; 124];
        bytes[..4].copy_from_slice(&124_u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&2_i32.to_le_bytes());
        bytes[8..12].copy_from_slice(&(if top_down { -2_i32 } else { 2 }).to_le_bytes());
        bytes[12..14].copy_from_slice(&1_u16.to_le_bytes());
        bytes[14..16].copy_from_slice(&32_u16.to_le_bytes());
        bytes[16..20].copy_from_slice(&3_u32.to_le_bytes()); // BI_BITFIELDS
        bytes[20..24].copy_from_slice(&16_u32.to_le_bytes());
        for (offset, mask) in [
            (40, 0x00FF_0000_u32),
            (44, 0x0000_FF00),
            (48, 0x0000_00FF),
            (52, 0xFF00_0000),
        ] {
            bytes[offset..offset + 4].copy_from_slice(&mask.to_le_bytes());
        }
        bytes[56..60].copy_from_slice(&0x7352_4742_u32.to_le_bytes()); // LCS_sRGB
        let red = [0, 0, 255, 255, 0, 0, 255, 255];
        let green = [0, 255, 0, 255, 0, 255, 0, 255];
        for row in if top_down { [red, green] } else { [green, red] } {
            bytes.extend_from_slice(&row);
        }
        bytes
    }

    #[cfg(windows)]
    #[test]
    fn dibv5_bitmap_rejects_invalid_headers_and_palette_bounds() {
        assert!(dibv5_bitmap(&[0; 123]).is_err());
        let mut bytes = dibv5_fixture(false);
        bytes[0] = 40;
        assert!(dibv5_bitmap(&bytes).is_err());
        bytes[0] = 124;
        bytes[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(dibv5_bitmap(&bytes).is_err());
        bytes[32..36].copy_from_slice(&0_u32.to_le_bytes());
        assert!(dibv5_bitmap(&bytes[..124]).is_err());
        let bitmap = dibv5_bitmap(&bytes).unwrap();
        assert_eq!(&bitmap[..2], b"BM");
        assert_eq!(u32::from_le_bytes(bitmap[10..14].try_into().unwrap()), 138);
        assert_eq!(&bitmap[14..], bytes);
    }

    #[cfg(windows)]
    #[test]
    fn dibv5_decodes_to_png_with_correct_pixels_and_orientation() {
        use std::os::windows::process::CommandExt;
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/round9-t2-images");
        for top_down in [false, true] {
            let bitmap = dibv5_bitmap(&dibv5_fixture(top_down)).unwrap();
            let path = directory.join(format!("dibv5-{}-{top_down}.png", std::process::id()));
            assert!(save_windows_image(&path, Some(&bitmap)).unwrap());
            assert!(
                std::fs::read(&path)
                    .unwrap()
                    .starts_with(b"\x89PNG\r\n\x1a\n")
            );
            let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join("System32/WindowsPowerShell/v1.0/powershell.exe");
            let output = std::process::Command::new(powershell)
                .args(["-NoProfile", "-NonInteractive", "-Command", r#"
Add-Type -AssemblyName System.Drawing
$image = [Drawing.Bitmap]::FromFile($env:CREWDESK_CLIPBOARD_FILE)
$top = $image.GetPixel(0, 0)
$bottom = $image.GetPixel(1, 1)
Write-Output "$($image.Width),$($image.Height);$($top.R),$($top.G),$($top.B);$($bottom.R),$($bottom.G),$($bottom.B)"
$image.Dispose()
"#])
                .env("CREWDESK_CLIPBOARD_FILE", &path)
                .creation_flags(0x0800_0000)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&output.stdout).trim(),
                "2,2;255,0,0;0,255,0"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_decoder_saves_to_canonical_brand_clipboard_path() {
        let mut directory = crate::brand::paths().unwrap().clipboard.clone();
        for index in 0..4 {
            directory.push(format!("原始長路徑-{index}-{}", "x".repeat(64)));
        }
        let path = directory.join(format!("dibv5-canonical-{}.png", std::process::id()));
        assert!(path.as_os_str().to_string_lossy().starts_with(r"\\?\"));
        assert!(path.as_os_str().len() > 260);
        let bitmap = dibv5_bitmap(&dibv5_fixture(false)).unwrap();
        assert!(save_windows_image(&path, Some(&bitmap)).unwrap());
        let png = std::fs::read(&path).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 2);
        assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 2);
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "reads the desktop clipboard; run manually with an image copied"]
    fn desktop_clipboard_image_smoke() {
        let path = read_image()
            .unwrap()
            .expect("copy an image before this smoke test");
        println!("Saved clipboard image: {}", path.display());
        assert!(std::fs::metadata(path).unwrap().len() > 0);
    }
}
