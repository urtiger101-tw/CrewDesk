"""Regenerate the PE icon from the first-party crewdesk_icon pixel pattern.

The pattern mirrors src/desktop_ui.rs::crewdesk_icon; it uses no external art
or fonts. ICO stores a bottom-up 32-bit BGRA DIB and its 1-bit AND mask.
"""

from pathlib import Path
import struct


def main():
    pixels = bytearray()
    mask = bytearray()
    for y in range(31, -1, -1):
        mask_row = 0
        for x in range(32):
            frame = (6 <= x <= 25 and 7 <= y <= 8) or (
                6 <= x <= 25 and 20 <= y <= 21
            ) or (6 <= x <= 7 and 7 <= y <= 21) or (
                24 <= x <= 25 and 7 <= y <= 21
            )
            prompt = (x == 10 and y in (11, 17)) or (
                x == 11 and y in (12, 16)
            ) or (x == 12 and y in (13, 15)) or (x == 13 and y == 14) or (
                15 <= x <= 21 and y == 17
            )
            stand = (15 <= x <= 16 and 22 <= y <= 26) or (
                10 <= x <= 21 and 26 <= y <= 27
            )
            if prompt or stand:
                rgba = (255, 255, 255, 255)
            elif frame:
                rgba = (128, 227, 206, 255)
            elif 2 <= x <= 29 and 2 <= y <= 29:
                rgba = (20, 37, 56, 255)
            else:
                rgba = (0, 0, 0, 0)
            r, g, b, a = rgba
            pixels.extend((b, g, r, a))
            if a == 0:
                mask_row |= 1 << (31 - x)
        mask.extend(mask_row.to_bytes(4, "big"))

    dib = struct.pack("<IiiHHIIiiII", 40, 32, 64, 1, 32, 0, len(pixels), 0, 0, 0, 0)
    dib += pixels + mask
    header = struct.pack("<HHH", 0, 1, 1)
    entry = struct.pack("<BBBBHHII", 32, 32, 0, 0, 1, 32, len(dib), 22)
    output = Path(__file__).resolve().parents[1] / "assets/crewdesk/crewdesk.ico"
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(header + entry + dib)


if __name__ == "__main__":
    main()
