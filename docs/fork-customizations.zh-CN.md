# Muluo126 定制版

本 fork 基于 [Lemxy/WinRust](https://github.com/Lemxy/WinRust)，保留原项目许可证。
当前定制来自 v0.7.1，后续通过三方合并吸收上游更新。

## 已合入的功能

- 全局文字字体可通过 `%ProgramData%\WinRust\font.txt` 设置；图标符号字体单独保留。
- `muluo-light` 预设：Claude 风格暖白底、红色强调、阿里巴巴方m、100% 图标与不透明任务栏。字体文件需自行安装，仓库不分发字体。
- Rust 桌面在静态壁纸下启用 ClearType，改善小字号边缘；透明动态壁纸使用原有兼容路径。
- 亮色金黄文件夹图标、回收站可用“清空回收站”按钮的红色文字。
- UNC 服务器根目录枚举 SMB 共享，支持共享根目录向上返回服务器。
- 左侧自定义快速访问的右键菜单提供“从快速访问取消固定”。
- 任务栏按可见图案处理透明留白，横向标志适度补偿大小，保留长宽比。
- 标准“打开文件”使用 Rust-explorer；支持单选、多选、取消、过滤与原生结果接口。Chrome 的未沙箱化 UtilWin 子进程在运行前接管，避免首次原生窗口闪现。

## 下载与安装

在 [build 工作流](https://github.com/Muluo126/WinRust/actions/workflows/build.yml) 的成功运行中下载：

1. **WinRust**：包含定制后的主安装程序 `plugin-launcher.exe`。
2. **WinRust-dialog-mod**：包含 `WinRust-dialog-mod-v0.4.zip`。解压并运行 `install.ps1` 安装文件选择模组。

默认接管名单包含 `Weixin.exe`、`WeChat.exe`、`chrome.exe`。修改
`%LOCALAPPDATA%\WinRust\dialog-bridge\native-apps.txt` 可增减应用；更新安装器保留已有名单。
同名 DLL 更新时若被应用映射占用，需要先关闭该应用。保存、文件夹选择、自定义传统模板/回调及其他未适配接口仍使用原生窗口。

预设可在具有写入 ProgramData 权限的 PowerShell 中应用：

```powershell
powershell -ExecutionPolicy Bypass -File scripts\apply-preset.ps1
```

脚本先备份原有预设；不会安装字体。应用完成后重启 WinRust 程序。
本机快速访问路径、个人应用名单、用户账号及本机备份均不进入仓库；包内只提供通用默认应用名单。

## 上游自动合并

[Sync upstream](https://github.com/Muluo126/WinRust/actions/workflows/sync-upstream.yml)
每 6 小时检查一次 `Lemxy/WinRust` 的 `main`，也可点 **Run workflow** 手动运行。
GitHub 的定时任务可能延迟，长期无活动的公共仓库也可能被平台暂停定时运行。

1. 新提交先进入 `automation/upstream-<上游提交>-<fork基线>` 候选分支，保留 fork 自有提交。
2. 无冲突时先检查候选工作流语法，再调用同一套 Windows 构建和测试，构建定制安装器与 v0.4 模组包。
3. 检查通过才快进更新 `main`。不对主分支使用强制推送。
4. 合并冲突或验证失败时创建 PR，主分支不变。手动修复候选分支后重新运行同步；自动流程会复用修复结果。
5. 如果检查期间 `main` 出现新提交，本次发布会停止，下次从新基线重新准备，避免覆盖你的修改。

自动任务推送使用 `GITHUB_TOKEN`，不会再触发普通 push 工作流，因此同步流程在发布前显式调用完整 build 工作流；构建产物保存在该次 Sync upstream 运行中。普通手动提交仍触发 build。

本功能同步**仓库源代码**，不会远程改动已安装的电脑。新版本构建后可从 Actions 下载并安装。
fork 的更新地址与模组仓库已指向 Muluo126，避免定制程序自动换回上游二进制。
目前未配置本 fork 的独立签名发行流程；原有签名校验完整保留，Actions 构建产物是当前分发方式。

## 本地构建与测试

需要 Windows x64、Rust MSVC 与 Visual Studio C++ 工具链。

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-all.ps1
powershell -ExecutionPolicy Bypass -File scripts\build-dialog-mod.ps1 -SkipRustBuild
cargo test --workspace
python scripts\test_sync_upstream.py
```

原生文件选择器的可交互测试说明见
[native/README.md](../plugins/dialog-bridge/native/README.md)。无人值守 CI 编译原生测试程序，交互桌面测试在本地运行。
Detours 的固定版本与 MIT 许可见对应 vendor 目录。
