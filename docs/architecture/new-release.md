# Updating versioning for package managers and whatnot

- macOS plist (`CFBundleShortVersionString`): `assets/macos/Info.plist`
- Rust: `Cargo.toml`

## Signature

`task release` builds `Aigent.app`, signs it ad hoc, so without a certificate, and installs it. For a release give the
fingerprint of the certificate Developer ID: `task release CODESIGN_IDENTITY=<fingerprint>`.
