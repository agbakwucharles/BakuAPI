# Installation

BakuAPI has no published downloads yet. `yarn tauri build` creates installers for the system it runs on, in `target/release/bundle`.

| System | Formats | Needs |
| --- | --- | --- |
| Linux x86-64 with glibc 2.35 or later: Fedora, Ubuntu 22.04, Debian 12 and later versions | `.AppImage`, `.deb`, `.rpm` | WebKitGTK 4.1, and a Secret Service provider such as GNOME Keyring, KWallet or KeePassXC |
| macOS 12 or later, Apple silicon or Intel | `.dmg` | Nothing else |
| Windows 10 or later, x86-64 | NSIS `.exe` | WebView2, which the installer adds if it is missing |

Red Hat Enterprise Linux 9 has glibc 2.34 and is therefore too old for a package built on Ubuntu 22.04. Build it on the system itself, or use RHEL 10 if it provides WebKitGTK 4.1.

So far only the macOS builds have been run, the Intel one through Rosetta. See [STATUS.md](STATUS.md).

## Build requirements

Install Rust 1.95, Node.js 22, Yarn 1, and on Linux these libraries:

```sh
# Fedora
sudo dnf install webkit2gtk4.1-devel librsvg2-devel @development-tools
# Ubuntu and Debian
sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev build-essential file patchelf
```

On Windows, install the Visual Studio C++ build tools, and either [NASM](https://www.nasm.us) or set `AWS_LC_SYS_PREBUILT_NASM=1`.

## Where data is kept

| What | Where |
| --- | --- |
| Workspaces | The folders you chose. New ones go to the app's data folder unless you pick another. |
| History, settings and approvals | `bakuapi.sqlite` in the data folder |
| Logs | `logs` in the data folder, limited in size, with credentials masked |
| Credentials | Keychain, Windows Credential Manager or Secret Service, under `app.techwithbaku.bakuapi` |

The data folder is `~/.local/share/app.techwithbaku.bakuapi` on Linux, `~/Library/Application Support/app.techwithbaku.bakuapi` on macOS, and `%APPDATA%\app.techwithbaku.bakuapi` on Windows.

## Signing

Builds are not signed or notarized unless you supply certificates.

- **macOS** blocks an unsigned download. After you have compared its checksum with the release page, open it from System Settings → Privacy & Security → Open Anyway. To sign, set the [Tauri signing variables](https://v2.tauri.app/distribute/sign/macos/) before building.
- **Windows** SmartScreen warns about an unsigned installer. See [Tauri's guide](https://v2.tauri.app/distribute/sign/windows/) to sign it.

## Remove

Uninstall the app as usual. To delete your data too, delete workspaces inside the app first, which also removes their stored credentials, and then delete the data folder.
