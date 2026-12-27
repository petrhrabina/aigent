Name:           aigent-git
Version:        0.4.6.{{{ git_dir_version }}}
Release:        1
Summary:        Lightning-fast and Powerful Code Editor written in Rust
License:        Apache-2.0
URL:            https://github.com/petrhrabina/aigent

VCS:            {{{ git_dir_vcs }}}
Source:        	{{{ git_dir_pack }}}

BuildRequires:  cargo fontconfig-devel libxkbcommon-x11-devel libxcb-devel vulkan-loader-devel wayland-devel openssl-devel pkgconf libxkbcommon-x11-devel

%description
Aigent is written in pure Rust, with a UI in Floem (also written in Rust).
It is designed with Rope Science from the Xi-Editor, enabling lightning-fast computation, and leverages wgpu for rendering.

%prep
{{{ git_dir_setup_macro }}}
cargo fetch --locked

%build
cargo build --profile release-lto --package lapce --frozen

%install
install -Dm755 target/release-lto/aigent %{buildroot}%{_bindir}/aigent
install -Dm644 extra/linux/dev.aigent.aigent.desktop %{buildroot}/usr/share/applications/dev.aigent.aigent.desktop
install -Dm644 extra/linux/dev.aigent.aigent.metainfo.xml %{buildroot}/usr/share/metainfo/dev.aigent.aigent.metainfo.xml
install -Dm644 extra/images/logo.png %{buildroot}/usr/share/pixmaps/dev.aigent.aigent.png

%files
%license LICENSE*
%doc *.md
%{_bindir}/aigent
/usr/share/applications/dev.aigent.aigent.desktop
/usr/share/metainfo/dev.aigent.aigent.metainfo.xml
/usr/share/pixmaps/dev.aigent.aigent.png

%changelog
* Mon Jan 01 2024 Jakub Panek
- See full changelog on GitHub
