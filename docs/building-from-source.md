## Building from source

It is easy to build Aigent from source on a GNU/Linux distribution. Cargo handles the build process, all you need to do, is ensure the correct dependencies are installed.

1. Install the Rust compiler and Cargo using [`rustup.rs`](https://rustup.rs/). If you already have the toolchain, ensure you are using latest Rust version.

2. Install dependencies for your operating system:

#### Ubuntu
```sh
sudo apt install clang libfontconfig-dev libxkbcommon-x11-dev pkg-config libvulkan-dev libwayland-dev xorg-dev libxcb-shape0-dev libxcb-xfixes0-dev
```
#### Fedora
```sh
sudo dnf install clang fontconfig-devel libxkbcommon-x11-devel libxcb-devel vulkan-loader-devel wayland-devel openssl-devel pkgconf
```
#### Void Linux
```sh
sudo xbps-install -S base-devel clang fontconfig-devel libxkbcommon-devel vulkan-loader wayland-devel
```

3. Clone this repository (this command will clone to your home directory):
```sh
git clone https://github.com/petrhrabina/aigent.git ~/aigent
```

4. `cd` into the repository, and run the build command with the release flag
```sh
cd ~/aigent
```

```sh
cargo install --path crates/lapce --bin aigent --profile release-lto --locked
```

> If you use a different distribution, and are having trouble finding appropriate dependencies, let us know in an issue!

Once Aigent is compiled, the executable will be available in `$HOME/.cargo/bin/aigent` and should be available in `PATH` automatically.
