# D2 build notes

The tag includes the two source trees used for the custom components. Keep them as siblings. The nested workflows and Nix files are upstream references and do not build the D2 installer.

* d2-764 is based on chewing/windows-chewing-tsf e7b2e8e2eed39f248e334ce0a0bf6cdb1232b935.
* windows-chewing-preferences is based on [e21ca21d](https://codeberg.org/chewing/windows-chewing-preferences/src/commit/e21ca21dfb695a95facc8e241ad19f1e1e2ec395). Both Cargo.lock files pin [libchewing](https://codeberg.org/chewing/libchewing/src/commit/9856979e4f458b3e155f7345a9f41437a8e5d41c).
* The unchanged editor is from [4e8f9ca8](https://codeberg.org/chewing/windows-chewing-editor/src/commit/4e8f9ca85b33973e819dd44f7e2b5809ea378e52). See d2-764/npins/sources.json and [upstream release](https://github.com/chewing/windows-chewing-tsf/releases/tag/v26.12.764) for other upstream sources and assets.

Use Windows x64, Rust 1.97.1 gnullvm with i686-pc-windows-gnullvm and x86_64-pc-windows-gnullvm targets, LLVM-MinGW UCRT, Node 24, npm 11 and WiX 6 with UI and Util extensions. Put the tool binaries on PATH. Use PowerShell from the source root. Set RC=llvm-rc, RUSTFLAGS=-Ctarget-feature=+crt-static, CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang and CARGO_TARGET_I686_PC_WINDOWS_GNULLVM_LINKER=i686-w64-mingw32-clang.

```powershell
Set-Location windows-chewing-preferences
npm ci
npm run build
Set-Location src-tauri
cargo build --locked --release --bin ChewingPreferences --features tauri/custom-protocol
Set-Location ../../d2-764
foreach ($arch in 'x86_64','i686') {
    cargo build --locked --release -p chewing_tip --features focus-rule-tests --target "$arch-pc-windows-gnullvm"
}
```

Stage a copy of d2-764/installer in d2-764/build/installer. Extract the x64 upstream 26.12.764 MSI with WiX msi decompile -x. Copy its five dict.* files to Dictionary without the dict. prefix. Copy chewing.ico, tsfreg.exe and WebView2Loader.dll unchanged. Rename chewing_cli.exe to chewing-cli.exe and ChewingEditor.exe to chewing-editor.exe. Use the newly built ChewingPreferences.exe. Create x64 and x86 directories. Use llvm-strip --strip-all -o to copy the new target release chewing_tip.dll files to x64/chewing_tip_x64.dll and x86/chewing_tip.dll respectively. Do not include the upstream TIP or preferences executable.

For tests, set CHEWING_TEST_DICTIONARY and CHEWING_PATH to the absolute staged Dictionary directory. Set CHEWING_USER_PATH to an isolated test directory. Use synthetic profiles in build/profile-legacy and build/profile-both for the optional migration checks. Never publish personal profiles.

```powershell
cargo test --locked -p chewing_tip -p chewing_tip_core --lib --features chewing_tip/focus-rule-tests
cargo test --locked -p chewing_tip --test down_candidates --features focus-rule-tests
Set-Location build/installer
wix build windows-chewing-tsf.wxs -arch x64 -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext -loc windows-chewing-tsf.wxl -culture zh-TW -o ../Chewing-D2-26.12.764.1-x64.msi
```

Use full extension DLL paths if not installed in the WiX extension cache. A rebuild may have a different product code and file hashes.
