# Direct file-dialog integration v0.4

This is the native companion to `mods/rust-dialog-picker.txt`. The command mod
starts `winrust-dialog-native.exe` as the current user. `native-apps.txt` contains
explicit executable basenames (no wildcard); the default package enables Weixin
and WeChat, plus Chrome. Only processes in the same session and architecture are eligible.

Chrome 158 opens file dialogs in an on-demand, unsandboxed
`chrome.mojom.UtilWin` child. The browser's `CreateProcessW` hook prepares only
that child with Detours before its entry point runs. This removes the first-open
race of the old polling loader. Sandboxed renderer, GPU, network and other child
processes are not injection targets; browser security settings are not changed.

The controller loads this package's DLL into those applications using the normal
Windows loader. Microsoft Detours intercepts `CoCreateInstance` for
`CLSID_FileOpenDialog` and the classic `GetOpenFileNameW` API. A COM proxy returns
real `IShellItem` / `IShellItemArray` selections after the Rust-explorer picker
exits. The replacement path never calls the original `IFileDialog::Show` or
`GetOpenFileNameW`; no native dialog is created or hidden. It is not a faster
post-show watcher. The old v0.2 watcher must be stopped.

Single/multiple selection, UTF-8 IPC/Unicode paths, cancellation, bounds checks,
`GetResult`, `GetResults`, `GetSelectedItems`, `OnFileOk` veto/retry, and modal owner
restoration are implemented. A picker crash cancels rather than unexpectedly
displaying a system dialog. The host's message queue continues pumping.

Save dialogs, folder pickers, ANSI `GetOpenFileNameA`, and classic dialogs using
custom templates/hooks retain their original UI. Additional app-specific controls
and shell virtual items are not reproduced. Explicitly pressing **Use system
dialog** opens the original dialog on purpose. Applications using another API or
architecture are not covered. There is no global system DLL/registry replacement,
security-process bypass, service, privilege escalation, or Rhai sandbox change.

Stopping the controller disables hooks, including previously created proxy
objects. Inert trampolines stay mapped until the app exits, avoiding unsafe DLL
unloading during calls. An uninstall may need the opted-in apps closed to remove
their mapped DLL. No application is terminated by the installer/uninstaller.

Build from a Visual Studio x64 developer prompt: `build.cmd`. Alternatively set
`WINRUST_MSVC_ENV` to an x64 environment batch file. Detours 4.0.1 source and MIT
license are vendored; upstream commit is recorded in `vendor/Detours/UPSTREAM.txt`.
`scripts/build-dialog-mod.ps1` discovers Visual Studio's x64 environment and
packages the companion plus Rust picker into `dist/WinRust-dialog-mod-v0.4.zip`.

Copy `rust-explorer-picker.exe` alongside the build outputs and run
`dialog-native-test-client.exe` for the owned-window integration suite. For the
external-loader test, allow only `dialog-native-test-client.exe` in
`native-apps.txt`, start the controller, then run the test client with `--external`.
A thread-local CBT observer counts native `#32770` window creation during all nine
replacement cases. Test UI Automation acts only on the fixture's owned picker and
two generated text files; it never acts on WeChat or uploads a file.

`../src/main.rs` retains the v0.2 watcher as a legacy diagnostic harness. It is
not started by the command mod and is not included in the v0.4 package.
