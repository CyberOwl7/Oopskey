# Oopskey

Spelling and grammar checking for everything you type on Windows. It runs entirely on your PC and never connects to the internet.

## Using it

Start `oopskey.exe`. It has no window, only an icon in the tray. Mistakes in the text field you are typing in get an underline: a red wave for spelling, a blue line for grammar.

- Rest the mouse on an underline to see suggestions, and click one to apply it.
- Or press **Ctrl+Alt+O** to open the mistake nearest the caret, then a number key to pick. Press it again for the mistake before that one, or Esc to close.
- Click the tray icon to pause, to leave one app alone, to choose American, British, Canadian, Australian or Indian English, to edit your dictionary, or to start Oopskey with Windows.

Some fields don't say where their words are on screen. Those get a red badge in the corner instead of underlines.

## What it leaves alone

- Password fields and read-only text.
- Terminals and password managers. The list is in `settings.json`.
- Links, paths, file names, @names, #tags and code-like words.
- Lines that are mostly not English.

Windows does not let a normal program read the windows of a program that runs as administrator, so those are not checked. The same goes for apps that draw their own text without telling Windows about it, such as Google Docs and most games.

## Privacy

Oopskey reads the focused field through UI Automation, the Windows interface for screen readers. It does not record keystrokes, and it keeps the text only in memory. The build fails if the program links any Windows networking library.

It saves three files in `%APPDATA%\Oopskey`: `settings.json`, `dictionary.txt` (your words) and `ignored.txt` (what you chose to ignore).

## Building

| Part | What it does |
| --- | --- |
| `crates/core` | The checker, on top of [Harper](https://github.com/Automattic/harper) (Apache 2.0). Works on any system. |
| `crates/windows` | Reading fields, underlines, suggestions and the tray icon. |

```
cargo test --release                                 # the checker, on any system
cargo test --release -p oopskey -- --test-threads=1  # real text boxes and Edge, on a Windows desktop
cargo build --profile dist -p oopskey                # target/dist/oopskey.exe
```
