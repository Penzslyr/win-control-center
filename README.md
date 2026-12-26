# Win Control Center

A small Windows 11 app for removing bloat, tuning settings and keeping a PC tidy. Before it changes a Windows setting it records the original value, so you can undo one change or all of them.

**[Download the installer](https://github.com/Penzslyr/win-control-center/releases/latest/download/WinControlCenter-Setup.exe)** (about 2 MB, Windows 11 64-bit)

![Debloat & Services: a list of preinstalled apps, each with a risk label and a Remove button](docs/images/debloat.png)

## Install

1. Download and run `WinControlCenter-Setup.exe`.
2. Windows may show **Windows protected your PC**, because the installer is not signed with a paid certificate. Choose **More info**, then **Run anyway**. If Smart App Control is on, Windows blocks unsigned apps completely and there is no such button.
3. Approve the administrator prompt. The app is installed in Program Files.

To make sure your download is intact, compare its hash with `SHA256SUMS.txt` on the [release page](https://github.com/Penzslyr/win-control-center/releases/latest):

```powershell
Get-FileHash .\WinControlCenter-Setup.exe
```

## What it does

| Page | What you can do there |
| --- | --- |
| Debloat & Services | Remove preinstalled apps and turn off services you do not need |
| Gaming & Latency | Set priority and CPU cores for a game while it runs |
| Startup & Background | See everything that starts with Windows, and turn it off or delay it |
| Power & Thermal | Switch power plans by charger or by the app in front |
| Network & Latency | Adjust network settings and measure ping before and after |
| Cleaner & Storage | Clear caches and see what takes up space |
| App Manager | Install and update apps through Windows Package Manager (winget) |
| Backup & Rescue | Undo changes, manage restore points, run quick repairs |
| Privacy & Updates | Reduce tracking and suggestions, pause or delay updates |
| Hardware Health | Load, memory, GPU temperature and drive health |

![Privacy & Updates: switches for Windows Update and tracking, each with a risk label](docs/images/privacy.png)

## Safety

- Every item is labeled **Safe**, **Caution** or **Expert**, with a sentence on what it affects.
- **Revert My Changes** on the Dashboard returns everything to how it was before you used the app.
- The app itself runs without administrator rights. A separate helper asks for them only when a change needs them, and it accepts only the actions built into the app.
- No telemetry. The network is used only by App Manager, the ping test, and repairs that need files from Windows Update.

**Some actions cannot be undone:** cleaned files, and app installs and updates. A removed preinstalled app can be installed again, but its data is gone.

This is an early version. Create a restore point before you change a lot, and start with the items marked Safe.

## Uninstall

Use **Revert My Changes** first if you want your old settings back, because uninstalling leaves your changes in place. Then remove the app in Windows Settings under **Apps > Installed apps**.

Change records stay in `%ProgramData%\WinControlCenter` and `%LocalAppData%\WinControlCenter`, so that you can still undo changes after installing the app again. Delete these folders if you no longer need them.

## Known limits

- CPU temperature is not shown, because reading it needs a kernel driver.
- Charger rules have not been tested on a laptop yet.
- Windows 10 is not supported. Most items are hidden there.

Found a problem? [Open an issue](https://github.com/Penzslyr/win-control-center/issues) with your Windows version and what you clicked.

## Build it yourself

You need [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and [Node.js](https://nodejs.org) 22 or newer.

```powershell
npm ci
npm run tauri dev    # run it during development
npm test             # all tests
npm run installer    # target\x86_64-pc-windows-msvc\release\bundle\nsis
```

The app is made with Tauri 2, Rust, React and TypeScript:

- `src`: the interface
- `src-tauri`: the app process, without administrator rights
- `crates/core`: the catalog of changes, and recording and undoing them
- `crates/helper`: the elevated helper
- `crates/protocol`: messages between the app and the helper
- `crates/winget`: access to Windows Package Manager

Installers on the release page are built by [GitHub Actions](.github/workflows/build.yml). Each one is installed on a clean Windows Server 2025 machine, where the available settings are changed and undone again.

## License

[MIT](LICENSE)

`Microsoft.Management.Deployment.winmd` comes from [winget-cli](https://github.com/microsoft/winget-cli), under its own [MIT License](crates/winget/LICENSE-winget-cli.txt).
