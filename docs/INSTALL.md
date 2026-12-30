# Installing and upgrading Bracer

Every download is on the [releases page](https://github.com/sukantamajhi/forge-ide/releases/latest).

| System | File |
|---|---|
| Windows 10 or 11 (64-bit) | `Bracer-Setup-<version>.exe` |
| Ubuntu 22.04 or newer, Debian 12 or newer | `bracer_<version>_amd64.deb` |
| Other Linux (64-bit, glibc 2.35 or newer) | the install script below, or `bracer-<version>-linux-x86_64.tar.gz` |

macOS is not supported yet. Musl systems (Alpine) are not either.

## Windows

1. Download `Bracer-Setup-<version>.exe` and run it. No administrator rights are needed.
2. The setup is not signed, so SmartScreen may say "Windows protected your PC". Choose **More info**, then **Run anyway**.
3. Pick what you want: a desktop icon, **Open with Bracer** in the right-click menus, and `bracer` on your `PATH`.

**Uninstall:** Settings > Apps > Bracer.

## Linux

**Ubuntu and Debian** (all users of the computer). In the folder you downloaded the file to:

```sh
sudo apt install ./bracer_<version>_amd64.deb
```

Uninstall with `sudo apt remove bracer`.

**Any distribution** (your user only, no root). This downloads the latest release, checks it, and tells you if a system library
is missing:

```sh
curl -fsSL https://raw.githubusercontent.com/sukantamajhi/forge-ide/main/site/install.sh | sh
```

**By hand:** unpack `bracer-<version>-linux-x86_64.tar.gz` and run `./install.sh` in the folder. `./install.sh --uninstall` removes it.

Bracer needs a graphics driver with Vulkan. If it does not start, run `vulkaninfo --summary` to check for one.

Inside WSL on Windows, start it with `WAYLAND_DISPLAY= bracer .`: WSL's Wayland display lacks something Bracer needs. Better still, use
the Windows version there.

## Upgrading

### From Bracer 0.3.0 or newer

- **Windows:** Help > **Check for Updates...**, **Download**, then **Restart and Update**. Unsaved edits are kept.
- **Linux:** Help > **Check for Updates...** tells you when there is a new version and opens its page. Then install it the same way
  as the first time; it replaces the old one.

### From Forge 0.1.0 or 0.2.0

Bracer is the new name of Forge. Those versions cannot update themselves, so do this once:

1. Save your work and close every Forge window.
2. Install Bracer as described above, the same way you installed Forge. You do not need to uninstall Forge first: the Bracer
   installer replaces it, including its shortcuts and right-click entries.

If you have scripts that run `forge`, change them to `bracer`.

**What is kept:** your settings, keybindings, extensions, open folders and unsaved edits. They stay in `%APPDATA%\Forge` on Windows
and `~/.config/forge` on Linux, which Bracer still uses. On Windows the program also stays in the folder you chose for Forge.

## Checking a download

GitHub shows a SHA-256 next to each file on the releases page. Compare it with:

```powershell
Get-FileHash .\Bracer-Setup-<version>.exe
```

```sh
sha256sum bracer_<version>_amd64.deb
```
