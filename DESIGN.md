# Design of the Letterpane window
The law for this window. Style: Dither terminal (68), palette: its own black, warm white and red. Both chosen by the owner, 31 December 2026.

- **Job of the screen:** a tool. Choose a file, adjust, apply. Nothing changes on the desktop before Apply.
- **Structure:** preview left and as large as possible, bare on the page; controls in one column of 340 right; status and the main button at the bottom. No cards, no boxes in boxes.
- **Density:** 24 between groups, 8 between label and control, 32 at the window edges.
- **Type:** Consolas only (on every Windows). Text 14, labels 14 bold, wordmark 20 bold capitals. Nothing under 13.
- **Shape:** no round corners, lines 1 px. Only the main button has torn edges.
- **Depth:** none. No shadow, glow or gradient.
- **Color:** #0B0B0B page, #161513 field, #F0EEEA text, #A39E96 explanations, #7A756D control borders, #34312D lines. One ink, #F0384F at first, the user may choose another. The ink marks the wordmark, the main button, the line under the active choice, a checked box, the chosen zone and the small arrow before an instruction. In the moving tiles it marks the running front and the name. Nothing else.
- **Errors:** amber #FFB454, always as a sentence. Never the ink.
- **Motion:** one element moves, the square tile, and only in two places: the opening and waiting. Everything else stands still; color changes take 150 ms at most. The preview of a video plays, see Live preview.
  - Opening: once in full (1.95 s: single tiles, flood of characters, the name as a stamp, a ring that leaves the window behind), afterwards only the ring (0.45 s). Any key, click or dropped file ends it. Files load beneath it.
  - Waiting: the block of 30 x 6 tiles, the same for reading a file, converting and putting it on the desktop. It lies on the preview, on the color of the page; the controls stay usable. It lies where the preview is or will be, and does not move when the file arrives.
  - Known share: the full tiles end exactly there and have no holes; a light pulse runs through them, the front beyond is in ink, and gray tiles fly to it through the empty part. The number stands below at the right; at 100 % no ink is left.
  - Unknown: four pictures in turn, 0.6 s each, no number. Each arrives with its own movement: tiles shoot in, glide over, squeeze together, join.
  - End: the block fills up in 0.15 s, then opens from the middle in 0.3 s, tile by tile; the words go first.
  - After converting that took over 1 s, the word comes before it opens: the full block squeezes, jumps and joins into COMPLETED in 0.9 s, heavy letters side by side of which only the openings are empty, with a thin joint between them. It stands 0.9 s, "It is on your desktop" below. Never after reading, an error or Cancel. Any key or click ends it and still does its work.
  - Tones of the tiles from #F0EEEA to #7A756D.
  - A few words below at the left say what is being done.
  - Under 0.3 s of waiting shows nothing; what is shown stays 0.4 s. After an error or Cancel it goes at once.
  - Things arrive tile by tile, fast at first, then slowing; nothing fades, bounces or flashes more than 3 times a second. 60 pictures a second, also at full HD; none when nothing waits.
  - Windows' "Animation effects" off: no opening, a still block with share and number, the word stands at once.
- **Live preview:** the preview and the original of a video play as the wallpaper will, the same 60 seconds at its 15 or 10 pictures a second. They stand still while a color is picked, a file is read or converted, and while the window is not in front. A check turns it off; it begins off with Windows' "Animation effects" off.
- **Original:** a small picture of the file, the same part as the preview, below a wide screen or beside a tall one, whichever leaves the preview larger. It has the word "Original" and is only looked at.
- **Zones:** the chosen one has a 2 px frame of ink with square corners to hold. Its middle moves it, its edges size it, everywhere else the picture moves. The pointer shows which.
- **Color picker:** a field of flat square tiles (strength to the right, brightness upwards) and a row of 36 hues above a slider. No smooth gradient. The square mark shows the exact color.
- **Words:** sentence case, short, verbs on buttons. Long explanations sit behind an "i".
- **Hands:** every control works by mouse and keyboard, 28 or more high, focus is a 2 px light frame.
