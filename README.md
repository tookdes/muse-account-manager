# Muse 账号管理器 · 经典版
仅维护 Muse。此分支在 v0.9.14 的本地数据库、登录和额度后端上，恢复了 v0.7.0（`cd2d411`）的桌面和移动界面；不是把整个程序降级到 v0.7。没有账号或额度随安装包分发。

- **隐私与更新：** 无内置广告、赞助横幅、上游遥测、诊断上传或后台下载网页补丁。升级请手动查看[本仓库的构建](https://github.com/tookdes/muse-account-manager/actions)。[核查记录与边界](docs/privacy-audit.md)。系统组件 WebView2 / WKWebView 和所登录的 Muse 网站不属于本项目。
- **Windows 显存：** 设置 → 常规 →「WebView2 软件渲染（关闭 GPU 加速）」。保存后从托盘完全退出并重新启动，管理页及账号子窗口一并生效；取消勾选并重启恢复。实际通过 WebView2 原生构建参数应用（包括管理员运行），并保持账号的独立代理配置。操作系统桌面合成仍可能占用少量显存；应以新启动 WebView2 浏览器进程的启动参数和 GPU 实测为准。
- **已有 sing-box：** Windows 设置 → 网络与诊断，可浏览/填写现有 `sing-box.exe` 的绝对路径，或清空恢复自动检测；无需重复安装。此设置仅保存在本机，没有 Windows 内置 sidecar 下载。用普通 HTTP/SOCKS 时不需要为了启动程序安装 sing-box。
- **旧账号与额度读取：** 延用 `com.ldjx.accountmanager`，Windows 的 `%APPDATA%\com.ldjx.accountmanager\accounts.db` 未改名；机器上的旧数据应先备份，尤其不要在管理器运行时只复制主数据库而漏掉 WAL。现有只读额度工具仍可按 Muse 筛选。非 Muse 记录不再展示或运行，不应为了切换此版本而清库。
- **安装包：** Windows x64 NSIS；iOS/iPadOS 16+ arm64 设备 IPA（未个人签名，不能直接安装，需自己的有效签名）。CI 不发布 Release，不内置私有签名资料。WebView2 Runtime 是 Windows 运行依赖。
- **构建：** `npm ci`、`npm run build`、`node --test tests/*.test.mjs`。各原生目标的确切构建命令见 [Windows / iOS CI](.github/workflows/release.yml)。

基于 [ldjx7/multi-agent-account-manager](https://github.com/ldjx7/multi-agent-account-manager)，保留上游署名与 [Apache 2.0 许可证](LICENSE)。
