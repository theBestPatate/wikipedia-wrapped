# Wikipedia Wrapped

So apparently, Wikipedia has a mobile application ? And if you've used it and you
were logged in, you can see a recap of what articles you've read this year ?

I thought that was weirdly cool, so I decided to make one for computer's users.
Of course Wikipedia couldn't do that for you without tracking you. Luckily, your
browser already does by storing every page you visit in a sqlite file.

So there it is, Wikipedia Wrapped.

Everything runs locally, so it's totally anonymous: nothing ever leaves your machine.

## Download
Grab the binary for your platform from the [latest release](https://github.com/theBestPatate/wikipedia-wrapped/releases/latest):

| Platform | Download |
|---|---|
| Linux (x86_64) | [wikipedia-wrapped-linux-x86_64](https://github.com/theBestPatate/wikipedia-wrapped/releases/latest/download/wikipedia-wrapped-linux-x86_64) |
| macOS (Apple Silicon) | [wikipedia-wrapped-macos-arm64](https://github.com/theBestPatate/wikipedia-wrapped/releases/latest/download/wikipedia-wrapped-macos-arm64) |
| macOS (Intel) | [wikipedia-wrapped-macos-x86_64](https://github.com/theBestPatate/wikipedia-wrapped/releases/latest/download/wikipedia-wrapped-macos-x86_64) |
| Windows (x86_64) | [wikipedia-wrapped-windows-x86_64.exe](https://github.com/theBestPatate/wikipedia-wrapped/releases/latest/download/wikipedia-wrapped-windows-x86_64.exe) |

On Linux and macOS, make it executable first: `chmod +x wikipedia-wrapped-...`. The binaries are unsigned, so macOS Gatekeeper and Windows SmartScreen may warn on first launch.

## Requirements
Nothing to install. The SQLite engine is bundled into the binary.

To run it, just execute the binary (see Usage below). To build it yourself you need a Rust toolchain (see rust-version in Cargo.toml):

    cargo build --release

## Usage
Run it — there are no options:

    wikipedia-wrapped

It looks for your browser history, builds a single self-contained HTML file covering the year so far, and opens it in your default browser. The file is written as wikipedia-wrapped-<year>.html in the current directory.

The table below shows where it looks:

| Browser | Linux | Windows | macOS |
|---|---|---|---|
| Firefox | `~/.mozilla/firefox/<profile>/places.sqlite` (snap: `~/snap/firefox/common/.mozilla/firefox/<profile>/`) | `%APPDATA%\Mozilla\Firefox\Profiles\<profile>\places.sqlite` | `~/Library/Application Support/Firefox/Profiles/<profile>/places.sqlite` |
| Chrome | `~/.config/google-chrome/Default/History` | `%LOCALAPPDATA%\Google\Chrome\User Data\Default\History` | `~/Library/Application Support/Google/Chrome/Default/History` |
| Edge | `~/.config/microsoft-edge/Default/History` | `%LOCALAPPDATA%\Microsoft\Edge\User Data\Default\History` | `~/Library/Application Support/Microsoft Edge/Default/History` |
| Brave | `~/.config/BraveSoftware/Brave-Browser/Default/History` | `%LOCALAPPDATA%\BraveSoftware\Brave-Browser\User Data\Default\History` | `~/Library/Application Support/BraveSoftware/Brave-Browser/Default/History` |

Chromium and Vivaldi use the same per-OS layout under their own directory names.
Other Chrome profiles are `Profile 1`, `Profile 2`... instead of `Default`.

## License
MIT, see LICENSE. Bundled third-party assets keep their own licenses: the fonts under `assets/fonts/` are SIL Open Font License 1.1, and ECharts (`assets/echarts.min.js`) is Apache-2.0 (see `assets/echarts-LICENSE.txt` and `assets/echarts-NOTICE.txt`).
