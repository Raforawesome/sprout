# Sprout

<p align="center">
  <img src="./.github/docs/sprout_home.png" alt="Sprout's mod list in the Stardew Night theme, with a switch for each mod and a Play button"><br>
  A simple GUI SMAPI mod manager for Stardew Valley.
</p>

---

## Features

- **Turn mods on and off** with a switch, or select several to change at once.
- **Profiles** are named sets of enabled mods, such as one for multiplayer, that you can switch between.
- **Saves** shows your farms with their friends, crops and animals, finds items in their chests, and can back farms up and restore them.
- **Play** starts the game with SMAPI.
- **Install and update SMAPI** without leaving the app.
- **Check for updates** to your mods, with links to the new versions.
- **Spot problems**, such as mods that need a newer version of SMAPI, or another mod that's missing, disabled or too old.
- **See what went wrong** the last time you played: mods that didn't load or had errors, and crashes.
- **See which keys your mods use**, and which ones several mods share.
- **Install from Nexus Mods** with the site's "Mod Manager Download" button. **Update All** goes through your outdated mods: press the button on each page, and the next one opens by itself.
- **Find mods** in SMAPI's list of known mods, with warnings about broken and abandoned ones.
- **Import and export** mods as zip files.
- **Themes**, including two inspired by the game: Stardew Night, which Sprout starts with, and Stardew.

<p align="center">
  <img src="./.github/docs/sprout_stardew.png" width="70%" alt="The same mod list in the Stardew theme, with parchment and wood"><br>
  The Stardew theme
</p>

## Getting started

1. Open Sprout and choose your Stardew Valley folder. You can change it later in the settings.
2. If you don't have [SMAPI](https://smapi.io) yet, press **Install SMAPI** next to the Play button. Mods need it.

Good to know:

- Disabled mods are moved out of the game's `Mods` folder and into Sprout's own, so SMAPI doesn't load them. Deleted mods go to the system trash.
- To update a mod, install the new version over it, from a zip or from Nexus Mods. It stays enabled or disabled and keeps its `config.json`, and the old version goes to the system trash. Other files that the mod saved in its folder go there too.
- Close the game before changing mods. SMAPI only loads them when the game starts.
- Steam copies start through Steam on macOS and Linux. On Windows, Sprout starts SMAPI directly, because Steam would start the game without it.
- Sprout installs and updates SMAPI by downloading its official installer from GitHub, checking it and running it on your game folder. This only happens when you click the button.
- Installing from Nexus Mods needs your personal API key, which you add in the settings. Sprout keeps it in a file that only your user account can read, and only sends it to Nexus Mods.
- On Windows and Linux, Sprout starts opening the links from Nexus Mods when you add your key. If another mod manager has them, it keeps them until you press **Use Sprout** in the settings.
- Checking for updates sends the IDs, versions and update sources of your mods, your SMAPI version and your operating system to [smapi.io](https://smapi.io). This only happens when you click the button.

## Development

- `src/` is the [Dioxus](https://dioxuslabs.com) interface.
- `crates/sprout-core/` finds, moves, imports and exports mods, checks for updates and starts the game. It has no UI code.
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

## License

Sprout is free software under the [GNU General Public License](LICENSE), version 3 or any later version. You can use, change and share it, and if you share a changed version, you have to share its source code under the same license.

[THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt) has the licenses of the libraries, fonts and styles that Sprout uses.
