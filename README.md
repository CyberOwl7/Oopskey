# Oopskey

Spelling and grammar checking for everything you type on Windows, in German and English. It runs entirely on your PC and never connects to the internet.

## Getting it

You need Windows 10 or 11 with

- [Git](https://git-scm.com/download/win),
- [Rust](https://rustup.rs), and
- the [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with "Desktop development with C++". The Rust installer offers them.

Clone this repository and run `scripts\Install Oopskey.cmd`, with a double-click or as a task in [RepoDeck](https://github.com/CyberOwl7/repodeck), where it is also behind the Deploy button. It builds Oopskey, puts it in `%LOCALAPPDATA%\Programs\Oopskey` and the start menu, and starts it. Run it again after a pull to update. Only building needs the internet, Oopskey itself never does.

To remove Oopskey, turn off "Start with Windows" and "Turn off built-in spellcheck" in its settings, close and reopen the programs that the latter names, quit it, and delete that folder and the start menu entry.

## Using it

Start Oopskey. It works from an icon in the tray, and its settings are behind that icon. Mistakes in the text field you are typing in get an underline: a red wave for spelling, a blue line for grammar.

- Rest the mouse on an underline to see suggestions, and click one to apply it.
- Or press **Ctrl+Alt+O** to open the mistake nearest the caret, then Enter for the best suggestion, the arrow keys for another one, or its number. Press the shortcut again for the mistake before that one, or Esc to close. The settings can change this shortcut or turn it off.
- To have mistakes corrected while you type, click the tray icon and turn on "Correct mistakes automatically". It is off at first. It changes only what is certainly wrong and was just typed, usually right behind the space that finishes the word. Words are corrected as you go. The grammar of a whole sentence follows once it is finished, which means a period, question mark or exclamation mark with a space or a short rest behind it. That can add a comma or an apostrophe, but the marks you typed stay. Ctrl+Z takes a correction back, and then that place stays as you wrote it. Everything else is still underlined. The **Auto-correct** page of the settings lists the last corrections. "Never again" there leaves such a word alone for good.
- Click the tray icon to turn Oopskey off, to pause it for an hour, or to leave one app alone. The icon is gray while nothing is checked.
- **Settings** in that menu, or starting Oopskey a second time, opens a window with everything else: German and English, unsure suggestions, the shortcut, the apps that are left alone, your dictionary with a search, what you chose to ignore, a dark or light theme, and starting with Windows. Changes count at once, and what you remove can be brought back with Undo.

Windows, browsers and many apps have a spellcheck of their own, which marks the same mistakes again. **Turn off built-in spellcheck** in the settings switches these off, and back to how they were when you turn it off again:

- Windows: "Autocorrect misspelled words", "Highlight misspelled words" and "Show text suggestions when typing on the physical keyboard" under Typing.
- Chrome, Edge and other Chromium browsers, Firefox, and apps made with Electron, such as Claude, Discord or Slack. They only take the change while they are closed, so the settings name those that you still have to quit, also from the tray, and open again. Discord turns its spellcheck on again at every start. The settings tell you when a program does that, and it can only be turned off there.

Not covered: Word and Outlook, the new Notepad, and web pages or apps with a checker of their own, such as Google Docs. Turn it off there yourself.

If you use [Beckon](https://github.com/CyberOwl7/Beckon), Oopskey pauses by itself while a game that Beckon recognizes is in front: it reads, marks and corrects nothing there. It goes on as soon as you switch to another window. "Pause in games" in the settings turns this off. Oopskey works the same without Beckon. The two talk through a window message on your PC, never over a network.

Some fields don't say where their words are on screen. Those get a red badge in the corner instead of underlines. Rest the mouse on it to go through the mistakes.

## What it leaves alone

- Password fields and read-only text.
- Games, when Beckon is running.
- Terminals and password managers. The list is under Apps in the settings.
- Links, paths, file names, @names, #tags and code-like words.
- Lines that are mostly neither German nor English.
- Small letters at the start, missing commas and missing periods in quick chat messages. "Also show unsure suggestions" in the settings brings the commas back.

Windows does not let a normal program read the windows of a program that runs as administrator, so those are not checked. The same goes for apps that draw their own text without telling Windows about it, such as Google Docs and most games.

## Privacy

Oopskey reads the focused field through UI Automation, the Windows interface for screen readers. It does not record keystrokes, and it keeps the text only in memory. While "Correct mistakes automatically" is on, it also counts how many keys are pressed, to know whether a field already shows all of them, and how many of them are the space bar, which finishes a word. It does not keep which other ones. Keys that you press in the moment of a correction wait until it is done, so that they don't land inside it, and are forgotten right after. The build fails if the program links any Windows networking library.

The last 20 automatic corrections are kept in memory for the list in the settings, until you clear it or quit Oopskey. They are never saved.

It saves these files in `%APPDATA%\Oopskey`: `settings.json`, `dictionary.txt` (your words), `ignored.txt` (what you chose to ignore) and, while the built-in spellcheck is turned off, `built-in-spellcheck.json` (how it was before). Only for that switch does it change files of other programs: one value in the preferences of each browser or app.

## How it is built

| Part | What it does |
| --- | --- |
| `vendor/flickwort` | [Flickwort](https://github.com/CyberOwl7/Flickwort) as a submodule. Its engine reads whole sentences with a small neural network that runs on the processor, and looks up mistakes that are known word by word. All correction data is there. |
| `crates/core` | Turns what the engine finds into issues for a text field, and decides what to correct automatically. Works on any system. |
| `crates/windows` | Reading fields, underlines, suggestions, the tray menu and the settings. Its windows follow the look of Beckon. |

```
git clone --recurse-submodules https://github.com/CyberOwl7/Oopskey
cargo test --release                                 # the checker, on any system
cargo test --release -p oopskey -- --test-threads=1  # real text boxes and Edge, on a Windows desktop
cargo build --profile dist -p oopskey                # target/dist/oopskey.exe
```

The scripts in `scripts` do the same with a double-click: `Build Oopskey`, `Test Oopskey` and `Install Oopskey`. They also get the submodule.

All correction data is in Flickwort, so that both apps learn from each other. To add a mistake, put it in Flickwort's `tools/known_mistakes_<code>.tsv`. Dependabot looks for news in Flickwort every day and opens a pull request here. To do it by hand, run `git submodule update --remote vendor/flickwort`, run the tests, and commit.

## License

[GPL 3.0](LICENSE), like Flickwort, whose German word list is made from igerman98, which is under the GPL. [THIRD-PARTY.md](THIRD-PARTY.md) names everything that comes from others, such as the word data and the known mistakes from [LanguageTool](https://github.com/languagetool-org/languagetool) and [Harper](https://github.com/Automattic/harper).
