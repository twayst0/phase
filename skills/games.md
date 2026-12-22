---
name: games
title: Playing games
title.tr: Oyun oynama
when: oyun, oyna, oynar, 2048, satranç, sudoku, mayın tarlası, dino, yılan oyunu, tetris, kelime oyunu, wordle, solitaire, game, play chess, minesweeper, snake game, puzzle, bulmaca
not: oynat, oyununu aç, oyunu aç, indir, kur
---
Play it to its end, round after round; one batch of moves is never the end.
- First find out how it is controlled: arrow keys, mouse, letters. Click once on the board so that it has the keyboard.
- Read the position from the picture of the view (`read_file` on the newest screenshot is right here), decide, make 4–12 moves in one `act`, read again. Fewer moves per batch when one mistake loses the game (chess, minesweeper: one move), more when moves are safe.
- Moves that need no thought: `repeat` with the pattern; it stops by itself when nothing on the board changes.
- 2048: keep the highest tile in one corner. Pattern {"type":"repeat","actions":[{"type":"key","keys":"left"},{"type":"key","keys":"down"}],"times":15}; when nothing moves any more press "right" once and "left" right after it; "up" only when nothing else moves, and "down" right after it.
- Lost: start again unless the user wanted one game. Won or a new level: go on.
- `done` only with `over` = the words on the screen that say the game is over, and the score in `text`.
