# Image preview floats

CrewDesk can show a picture in a floating card over the pane that produced it. Use it to
put a screenshot, chart or generated image in front of the human without leaving the terminal.

## For agents

Run this from inside your own pane (the hub sets `CREWDESK_PANE_ID`):

```sh
crewdesk-hub image show ./out/chart.png
crewdesk-hub image show /abs/path/shot.png --title "Login page, after fix"
```

- `PATH` is a PNG file, absolute or relative to the current directory, up to 32 MiB and
  8192 x 8192 px. Other formats are not supported yet; convert them to PNG first.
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

- Daemon and CLI: `src/image_preview.rs` (`show_for_pane`, `run_show_cli`, `prepare_preview_titled`).
- GUI card: `src/desktop_acme/image_float.rs`; pointer routing in
  `src/desktop_acme/host/pointer.rs`. The pure geometry (`moved_rect`, `resized_rect`,
  `zoom_at`, `clamp_pan`) is unit tested.
- The title travels inside the PNG as an iTXt `Title` chunk, so the wire format is unchanged and
  older GUIs simply ignore it. The GUI reads it with `image_preview::note_png_title` when a
  preview arrives and shows it with `image_preview::title_of`.
