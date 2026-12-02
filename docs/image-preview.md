# Image preview floats

CrewDesk can show a picture in a floating card over the pane that produced it. Use it to
put a screenshot, chart or generated image in front of the human without leaving the terminal.

## Image links (automatic)

When an image link appears on a pane's screen, the hub shows that image in the pane's floating
card by itself. Nobody has to run a command; the card, its controls and its limits are the same
as for `image show`.

A link is one of these. The file must end in `.png`, `.jpg` or `.jpeg`.

| Kind | Examples |
|---|---|
| Web address | `https://example.com/chart.png`, `http://host/shot.jpeg` |
| Absolute path | `C:\out\a.png`, `/tmp/a.png` |
| Home path | `~/a.png` |
| Relative path | `./out/chart.png`, `out/chart.png` (against the pane's start directory) |
| `file://` address | `file:///C:/out/a.png` |

- Quote paths that contain spaces.
- UNC paths (`\\server\share\...`) are ignored.
- JPEG is supported as well as PNG, also by `image show`. GIF, WebP and SVG are not.
  JPEG EXIF orientation is not applied.

The hub scans the screen when the pane's output has been quiet for about 400 ms. Only the
visible screen is scanned, not the scrollback. At most 2 new links are taken per scan, the
lowest on the screen first. Each link is handled once per pane: if the human closes the card,
it does not come back while the link stays on screen. A local file that is written again (new
size or modified time) is shown again. Scans run only while a desktop window on the same
machine is attached; a screen that changed while none was attached is scanned when one attaches.

Set the key `image_links` (also accepted as `image-links`) in the CrewDesk config file:

| Value | Effect |
|---|---|
| `all` (default) | Web addresses and local paths |
| `local` | Local paths only. The hub makes no network request for this feature. |
| `off` | No automatic preview |

The value can also be changed on a running hub with the command `set image-links VALUE`; it
applies from the next scan, and a download that has not started yet is skipped.

Web addresses are downloaded by the hub, with these limits:

- http and https only. No proxy, no cookies, no credentials in the URL.
- Only public internet addresses are contacted. Loopback, private LAN, link-local and similar
  addresses are refused, also after a redirect or when a name resolves to them.
- At most 3 redirects, never from https down to http.
- At most 16 MiB and 15 seconds.
- The response must really be a PNG or JPEG.

**Privacy:** with `all`, text printed in a pane can make the hub send a GET request to a public
server. That server learns the machine's IP address and that the link was displayed. Set
`image_links = "local"` or `"off"` if you do not want this.

Failures (not found, refused, not an image, too large) are written to the hub log only.
Nothing is printed into the pane.

## For agents

Run this from inside your own pane (the hub sets `CREWDESK_PANE_ID`):

```sh
crewdesk-hub image show ./out/chart.png
crewdesk-hub image show /abs/path/shot.png --title "Login page, after fix"
```

- `PATH` is a PNG or JPEG file, absolute or relative to the current directory, up to 32 MiB and
  8192 x 8192 px. Other formats (GIF, WebP, SVG) are not supported yet; convert them to PNG or
  JPEG first.
- Printing the path or URL of an image in your pane output is enough for the human to see it
  (see [Image links](#image-links-automatic)). Use `image show` to set a title, or to show a file
  whose path is not on screen.
- `--title T` is the card header. It defaults to the file name (at most 120 characters).
- `--pane pN` is optional. It must equal `CREWDESK_PANE_ID`; any other pane is rejected, so
  an agent can only draw over its own pane.
- Exit codes: 0 shown, 1 the daemon or the image failed (JSON error on stderr), 2 bad
  arguments. On success stdout is `{"result": {"accepted": true, "id": ..., "revision": ...}}`.
- Showing the same file again replaces the card in place (same id, new revision) and brings
  it back if the human had closed it. A different file adds a card; the card header has
  `‹ ›` buttons to page through them (up to 4 per pane, newest first).
- The older `crewdesk-hub integration image-preview --pane pN --file ABS.png` still works.

The image is re-encoded as PNG before it is sent: the long edge is reduced (largest of
1600, 1280, 1024, 768, 512 px that fits) until the result is within the wire limits.
Today the wire limits are 1024 px and 600 KiB (`crewdesk-proto`), so the effective long edge is
1024 px; raising those constants raises the quality with no other change.

Previews live in the hub's memory only (4 per pane, 16 MiB in total) and vanish when the pane
closes or the hub restarts.

## For humans

The card floats at the top right of the pane.

| Action | Result |
|---|---|
| Drag the header | Move the card. It stays inside its pane. |
| Drag the bottom-right grip | Resize the card (minimum 200 x 140). |
| Mouse wheel over the image | Zoom 1x to 4x around the pointer. |
| Drag the image while zoomed | Pan. |
| Double-click the image | Reset zoom and pan. |
| `×` | Put the card away (it returns when the image is updated). |
| `‹` `›` | Previous or next image of the pane. |

Position, size and zoom are remembered per pane and image for the rest of the GUI session.
At 1x the image is fitted to the card (never enlarged past 2x).

## Developers

- Daemon and CLI: `src/image_preview/` (`mod.rs`, `show.rs` for `show_for_pane` and
  `run_show_cli`, `codec.rs` for `prepare_preview_titled`, `cli.rs`, `store.rs`).
- Image links: `src/image_preview/link.rs` (link finder), `src/image_preview/fetch.rs`
  (restricted downloader), `src/image_preview/auto.rs` (screen scan, per-pane memory, worker).
- GUI card: `src/desktop_acme/image_float.rs`; pointer routing in
  `src/desktop_acme/host/pointer.rs`. The pure geometry (`moved_rect`, `resized_rect`,
  `zoom_at`, `clamp_pan`) is unit tested.
- The title travels inside the PNG as an iTXt `Title` chunk, so the wire format is unchanged and
  older GUIs simply ignore it. The GUI reads it with `image_preview::note_png_title` when a
  preview arrives and shows it with `image_preview::title_of`.
