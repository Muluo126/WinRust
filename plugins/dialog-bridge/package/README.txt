Rust-explorer 文件选择接管 v0.4（Windows x64）

安装：解压后运行 powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
默认启用微信和 Chrome；已有 native-apps.txt 应用名单会保留。
安装更新时如提示 DLL 正被使用，请关闭已接管的应用后重试。

应用名单：%LOCALAPPDATA%\WinRust\dialog-bridge\native-apps.txt
每行填一个 exe 文件名。程序会读取修改；新建的标准打开窗口使用 Rust-explorer。
WinRust 搜索中可找到“启动文件选择接管”“停止文件选择接管”“配置文件选择接管”。

v0.4 在 Chrome 创建未沙箱化的 UtilWin 文件选择子进程时，提前加载接管模块，避免轮询来不及导致先出现原生窗口。它不修改 Chrome 的沙箱或安全设置。

支持 IFileOpenDialog 和 GetOpenFileNameW、单选/多选、文件类型过滤、中文路径、取消和验证重选。左侧已固定文件夹可右键“从快速访问取消固定”。
保存、文件夹选择、自定义传统回调/模板和其他未适配接口仍使用原生界面。“使用系统窗口”是主动退回原生窗口。

卸载：运行 uninstall.ps1。若提示 DISABLED，请关闭接管名单中的应用后再次执行，即可删除仍被映射的 DLL。卸载不会强制结束应用。

源码、构建记录和上游同步： https://github.com/Muluo126/WinRust
Microsoft Detours 使用 MIT 许可，许可证随包保留。字体文件不包含在本包中。
