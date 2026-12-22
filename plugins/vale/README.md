# Vale

Checks the style of your subtitles with [Vale](https://vale.sh), the prose linter, and shows each alert as a problem.

- **What it marks.** Each Vale alert in a Line's text and translation shows in the Problems list, as a squiggle under the words in the line editor and as a mark in the Grid. Vale's errors are errors, its warnings are warnings, and its suggestions are information.
- **When.** A moment after you stop typing, when a file opens, when a setting changes, and on **Check with Vale now**.
- **Tags.** Override tags, `\N`, `\n` and `\h` are left out of the check, and each squiggle sits on the words Vale meant.
- **What it skips.** Generated Lines, and comment Lines that hold karaoke templates, code, graphs or karaoke sources (Effect `template`, `code`, `mixin`, `graph` or `karaoke`), as well as Lines with Effect `fx`.
- **Not skipped yet.** `.hss` karaoke blocks and included Lines are still checked: the Hikari API doesn't mark them yet ([#2349](https://github.com/altqx/hikari/issues/2349)).

## The bundled style set

With no `.vale.ini` set, the plugin uses its own small style set:

- **Repetition** (Vale's own): "the the".
- **Wordiness**: "in order to" for "to", and other phrases that take room a subtitle hasn't got.
- **Punctuation**: "!!", "??" and "....".
- **Spacing**: a comma or semicolon with no space after it.

Vale's spelling check is off, since subtitles are full of names. The Typos plugin marks misspellings.

## Settings

In Settings › Plugins › Vale:

- **Your .vale.ini.** Empty uses the bundled style set. Otherwise, the path of a `.vale.ini` inside a folder you choose, such as `.vale.ini`. HikariSub asks for that folder the first time. The `StylesPath` the file names must be inside the folder too. Vale reads both from there, read-only. Run `vale sync` yourself first if the file names packages. A Project can set its own.
- **Show alerts from.** Suggestion, Warning or Error, Vale's `MinAlertLevel`. It replaces the one in your `.vale.ini`.
- **Check.** Text and translation, Text, or Translation.

## Needs

- **Runs a program.** HikariSub downloads Vale 3.31.0 (3.26.0 on Windows) for your computer from its GitHub release when you install the plugin, checks it against the hash in the manifest, and runs it in HikariSub's sandbox.
- **Windows gets Vale 3.26.0,** because Vale 3.27 and newer for Windows can't start in the sandbox. The bundled styles give the same alerts with both. In your own setup, styles made for a newer Vale don't work there: with the current Harper package, Vale stops with an error and shows no alerts.
- **No internet when it runs.** Vale gets no network access, and the plugin downloads no styles; your subtitles never leave your computer.
- **Starts with HikariSub.** It uses a timer to check again a moment after you stop typing.
- **Your Vale folder,** read-only, and only when you set a `.vale.ini`.

Vale is by Joseph Kato and others, under the MIT licence.
