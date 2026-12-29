# Sprout

<p align="center" width="100%">
  <img src="./.github/docs/sprout_home.png"><br>
  A simple GUI SMAPI mod manager for Stardew Valley.
</p>

---

Note: Sprout requires SMAPI to already be installed manually. Automatic installation may be supported in the future.

## Development

- `src/` is the [Dioxus](https://dioxuslabs.com) interface.
- `crates/sprout-core/` finds, moves, imports and exports mods. It has no UI code.

```sh
cargo run                                                 # start the app
cargo test --workspace                                    # run the tests
dx bundle --desktop --release --package-types macos       # build the app bundle
```

Bundling needs the Dioxus CLI (`cargo install dioxus-cli`). Use `--package-types deb` on Linux.
