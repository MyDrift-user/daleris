# Building Daleris

You need [Rust](https://rustup.rs).

```sh
cargo build --release
```

The program ends up in `target/release/`. On Windows, `cargo build --release --workspace` also builds the launcher and the 64-bit file dialog DLL for the Windows Explorer switches, which look for them next to the program. For 32-bit apps, also build `daleris-dialogs` for `i686-pc-windows-msvc` (or `-gnu`).

On Debian or Ubuntu, install these libraries first:

```sh
sudo apt install libxkbcommon-dev libgl1-mesa-dev libwayland-dev libx11-dev
```

## Releasing

Every push is built on all three systems by the CI workflow. Releases only start by hand:

1. Raise `version` in `Cargo.toml` and push. A version can't change once it's released, because updates go by the number.
2. Go to **Actions > Release > Run workflow**. Turning off **Publish** only builds and tests, leaving the files on the run.

Publishing waits for an approval on GitHub, as the signing key is a secret of the protected `release` environment. If that key is lost or leaks, a release signed with the offline backup key can still reach every copy, and replace it.

The workflow builds every download, installs and starts the Linux and macOS packages to test them (Linux on clean distro containers), checks that the Windows installers install and uninstall, tags `v<version>` and publishes a GitHub Release with the downloads.

## Where things are

```
src/
  main.rs                 entry point
  app.rs, app/            the interface: tabs, list, sidebar, menus, properties, settings
  app/picker.rs           Daleris as an app's Open or Save dialog
  app/transfers.rs        the process and window for file transfers
  fileops.rs              copying, moving, deleting and undoing, on many files at once
  recycled.rs             putting things back from the Recycle Bin
  remote/                 SFTP, FTP and WebDAV servers; installer/test/servers.sh starts some to test with
  theme.rs                colours, corners, sizes, icons and logo of both looks
  motion.rs               what moves in Daleris's own look: springs, and the Animations setting
  live.rs                 icons that move under the pointer and with a click; how is in assets/icons/commands.svgs, as {ready|at rest|done}
  app/shapes.rs           the sheets, tabs and groups of commands of that look
  search.rs               parallel crawler, index and query language
  listing.rs              sorting and the filter panel
  dirsize.rs              background folder sizes
  git.rs, git/            what the installed git says about a folder, what it does with servers and branches, and what keeps it from running anything
  bg.rs                   background work that may hang on a server nobody answers for
  fscommon.rs             file system types every platform shares
  fsx.rs, shell.rs        Windows file system and shell integration
  fsx_unix.rs, shell_unix.rs  the same for Linux and macOS
  policy.rs               Group Policy, and the policy file on Linux and macOS
  update.rs               signed updates from GitHub releases
  logging.rs              the log file and crash capture
  integration*.rs         the Windows Explorer switches
crates/
  integration/            what the program, launcher and DLL share
  open/                   the launcher Windows runs for folders and Win + E
  dialogs/                the file dialog DLL
  shell-test/             a test program that does what apps do with the shell
PolicyDefinitions/        ADMX / ADML templates
assets/logos/             the logos as SVG; build.sh makes the app and installer icons from them
installer/                setup.exe (Inno Setup) and MSI (WiX) definitions
  windows/                packaging, installer tests and the update test
  linux/, macos/          AppImage, deb, rpm, Arch, dmg and pkg packaging and tests
```
