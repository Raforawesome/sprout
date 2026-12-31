<h1 align="center">Sprout</h1>

<p align="center">
  A simple mod manager for Stardew Valley, on Windows, macOS and Linux.
</p>

<p align="center">
  <a href="https://github.com/Raforawesome/sprout/releases/latest"><b>Download</b></a> ·
  <a href="#install">Install</a> ·
  <a href="#getting-started">Getting started</a> ·
  <a href="#questions">Questions</a>
</p>

<p align="center">
  <img src="./.github/docs/sprout_home.png" width="85%" alt="Sprout's list of mods, with a switch for each one and a Play button">
</p>

Sprout installs your mods, keeps them up to date and turns them on and off with a switch. It sets up [SMAPI](https://smapi.io), which mods need to run, and it can back up your farms too.

## Install

Download the file for your computer from the [latest release](https://github.com/Raforawesome/sprout/releases/latest). You need your own copy of Stardew Valley.

| Computer | File |
| --- | --- |
| Windows | `sprout-windows-x86_64-setup.exe` |
| Mac with Apple silicon (M1 or newer) | `sprout-macos-silicon.zip` |
| Mac with an Intel processor | `sprout-macos-intel.zip` |
| Ubuntu 24.04, Debian 13 or newer | `sprout-linux-x86_64.tar.gz` |

Windows and macOS warn you the first time, because Sprout isn't signed with a paid developer certificate. Only continue if you downloaded it from this page.

<details>
<summary><b>Windows</b></summary>

1. Open the file you downloaded.
2. If Windows says that it protected your PC, choose **More info**, then **Run anyway**.
3. Follow the installer, then open Sprout from the Start menu.

</details>

<details>
<summary><b>macOS</b></summary>

1. Open the zip, and move Sprout to your Applications folder.
2. Open Sprout. macOS says that it can't check the app, so close that message.
3. Go to **System Settings > Privacy & Security**, scroll down to **Security** and choose **Open Anyway**. You only have to do this once for each version.

</details>

<details>
<summary><b>Linux</b></summary>

In the folder with the file you downloaded:

```sh
tar -xzf sprout-linux-x86_64.tar.gz
sudo apt install ./sprout_*_amd64.deb
```

</details>

## Getting started

1. Open Sprout and choose your Stardew Valley folder. In Steam, right-click the game and choose **Manage > Browse local files** to find it.
2. If you don't have SMAPI yet, press **Install SMAPI** next to the Play button.
3. Add mods, in either of these ways:
   - Press **Import** and choose a mod's zip file.
   - Use the **Mod Manager Download** button on [Nexus Mods](https://www.nexusmods.com/stardewvalley). This needs your API key, which you add in Sprout's settings.
4. Press **Play**.

Close the game before you change your mods. SMAPI only loads them when the game starts.

## What it can do

**Your mods**
- Turn mods on and off, one at a time or several at once.
- Keep **profiles**, such as one set of mods for multiplayer and one for playing alone.
- Find new mods, with warnings about broken and abandoned ones.
- Check for updates, and go through all the outdated mods from Nexus Mods with **Update All**.
- Import and export mods as zip files.

**When something's wrong**
- See which mods need another mod, or a newer version of SMAPI.
- See which mods had errors or didn't load the last time you played.
- See which keys your mods use, and which ones several mods share.

**Your farms**
- Look at a farm's friends, crops, animals and progress.
- Search every chest for an item.
- Back up a farm, and go back to an earlier backup.

<p align="center">
  <img src="./.github/docs/sprout_farm.png" width="49%" alt="A farm's money, skills, friends, progress and quests">
  <img src="./.github/docs/sprout_stardew.png" width="49%" alt="The list of mods in the Stardew theme, with parchment and wood">
</p>

There are light and dark themes too, including two inspired by the game.

## Questions

**Will updating a mod reset its settings?**
No. It keeps its `config.json`, and stays on or off. The old version goes to the trash, along with any other files that the mod saved in its folder.

**Where do mods go when I turn them off?**
Into Sprout's own folder, so that SMAPI doesn't load them. Turn them back on before you uninstall Sprout, or find them in the `disabled` folder here:

| System | Sprout's folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\.sprout` |
| macOS | `~/Library/Application Support/.sprout` |
| Linux | `~/.local/share/.sprout` |

Your backups are there as well, in `backups`.

**Nexus Mods opens another mod manager. How do I change that?**
On Windows and Linux, press **Use Sprout** in the settings. Sprout doesn't take the links over from another app by itself.

**Does it start the game through Steam?**
On macOS and Linux, yes, if you have the Steam version. On Windows, Sprout starts SMAPI directly, because Steam would start the game without it.

**What does Sprout send over the internet?**
It has no ads, accounts or tracking. It only goes online when you use these:

- **Check for Updates** sends the IDs, versions and update sources of your mods, your SMAPI version and your operating system to [smapi.io](https://smapi.io).
- **Download Mods** gets SMAPI's list of known mods from GitHub.
- **Install SMAPI** gets the official installer from GitHub and checks it before running it.
- **Nexus Mods** downloads use your API key. Sprout only sends it to Nexus Mods, and keeps it in a file that only your user account can read.

**Something isn't working. Where can I get help?**
[Open an issue](https://github.com/Raforawesome/sprout/issues), and say which system you use. If a mod doesn't work, its own page is the best place to ask.

Sprout is a fan project. It isn't affiliated with ConcernedApe, SMAPI or Nexus Mods.

## License

Sprout is free software under the [GNU General Public License](LICENSE), version 3 or any later version. You can use, change and share it, and if you share a changed version, you have to share its source code under the same license.

[THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt) has the licenses of the libraries, fonts and styles that Sprout uses.

## Development

- `src/` is the [Dioxus](https://dioxuslabs.com) interface.
- `crates/sprout-core/` does the work: it manages mods, reads saves and logs, checks for updates and starts the game. It has no UI code.
- `public/global.css` has the custom styles and the Stardew themes. The other themes come from [daisyUI](https://daisyui.com).

```sh
cargo run                                                 # start the app
cargo test --workspace                                    # run the tests
cargo test -p sprout-core -- --ignored real_service       # try the real update service
cargo test -p sprout-core -- --ignored real_installer     # install the real SMAPI in a fake game
dx bundle --desktop --release --package-types macos       # build the app bundle

# list the licenses again after changing dependencies
cargo about generate --locked --fail -c packaging/about.toml -o THIRD_PARTY_LICENSES.txt packaging/third-party.hbs
```

Bundling needs the Dioxus CLI (`cargo install dioxus-cli`). Use `--package-types deb` on Linux. Listing the licenses needs `cargo install cargo-about --version 0.9.3 --features cli`.
