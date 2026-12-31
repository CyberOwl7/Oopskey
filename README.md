# Oopskey

Spelling and grammar checking for everything you type on Windows, in German and English. It runs entirely on your PC and never connects to the internet.

## Using it

Start `oopskey.exe`. It has no window, only an icon in the tray. Mistakes in the text field you are typing in get an underline: a red wave for spelling, a blue line for grammar.

- Rest the mouse on an underline to see suggestions, and click one to apply it.
- Or press **Ctrl+Alt+O** to open the mistake nearest the caret, then a number key to pick. Press it again for the mistake before that one, or Esc to close.
- Click the tray icon to pause, to leave one app alone, to turn German or English off, to see unsure suggestions too, to edit your dictionary, or to start Oopskey with Windows.

Some fields don't say where their words are on screen. Those get a red badge in the corner instead of underlines.

## What it leaves alone

- Password fields and read-only text.
- Terminals and password managers. The list is in `settings.json`.
- Links, paths, file names, @names, #tags and code-like words.
- Lines that are mostly neither German nor English.
- Small letters at the start, missing commas and missing periods in quick chat messages. "Also show unsure suggestions" in the tray menu brings the commas back.

Windows does not let a normal program read the windows of a program that runs as administrator, so those are not checked. The same goes for apps that draw their own text without telling Windows about it, such as Google Docs and most games.

## Privacy

Oopskey reads the focused field through UI Automation, the Windows interface for screen readers. It does not record keystrokes, and it keeps the text only in memory. The build fails if the program links any Windows networking library.

It saves three files in `%APPDATA%\Oopskey`: `settings.json`, `dictionary.txt` (your words) and `ignored.txt` (what you chose to ignore).

## How it is built

| Part | What it does |
| --- | --- |
| `vendor/flickwort` | [Flickwort](https://github.com/CyberOwl7/Flickwort) as a submodule. Its engine reads whole sentences with a small neural network that runs on the processor. |
| `crates/core` | Turns what the engine finds into issues for a text field, and adds rules and a list of phrases for what the network overlooks. Works on any system. |
| `crates/windows` | Reading fields, underlines, suggestions and the tray icon. |

```
git clone --recurse-submodules https://github.com/CyberOwl7/Oopskey
cargo test --release                                 # the checker, on any system
cargo test --release -p oopskey -- --test-threads=1  # real text boxes and Edge, on a Windows desktop
cargo build --profile dist -p oopskey                # target/dist/oopskey.exe
```

To get the newest engine and networks from Flickwort, run `git submodule update --remote vendor/flickwort`, run the tests, and commit.

## License

[GPL 3.0](LICENSE), like Flickwort, whose German word list is made from igerman98, which is under the GPL. [THIRD-PARTY.md](THIRD-PARTY.md) names everything that comes from others, such as the word data and the phrases from [Harper](https://github.com/Automattic/harper).
