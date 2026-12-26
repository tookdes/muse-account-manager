# Muse 专用版：公开源码隐私审计

审计基线 [19abed8 / v0.9.14](https://github.com/tookdes/muse-account-manager/tree/19abed8bf2fc4870aca5974bc90af70c60a813a3)。结论来自静态源码，不是对已安装官方二进制的抓包或对作者动机的判断。

| 项目 | 基线可验证行为 | 本 fork 的处理 |
| --- | --- | --- |
| 使用遥测 | [默认开启](https://github.com/tookdes/muse-account-manager/blob/19abed8/src-tauri/src/storage.rs#L856-L865)。[启动 5 秒、其后每 120 秒](https://github.com/tookdes/muse-account-manager/blob/19abed8/src-tauri/src/session_manager/mod.rs#L4602-L4653)，云登录、关窗另触发。仅编译配置了官方服务地址时可上报；干净社区源码未注入该地址则直接返回。 | 删除调度、记录调用、持久安装 ID 的创建读取、网络发送、IPC 命令与权限；旧设置为 true 也不可能重新启用此路径。旧安装目录已有的 ID 不读不写，不破坏历史资料。 |
| 发送的字段 | [POST /v1/telemetry/batch](https://github.com/tookdes/muse-account-manager/blob/19abed8/src-tauri/src/observability.rs#L665-L716)：installId、系统/架构、appVersion、locale、Pro 标志和功能名/次数（如启动、导入、切账号、聊天发送、赞助展示）。空事件批次也可能发送。登录同源官方叠号云时带云账号 Bearer，不是 Muse Cookie。 | 删除整个端点。这个 payload 没有对话正文或 Muse 密码字段；不能据此断言官方版窃取账号或反证其所有闭源模块都安全。 |
| 手动诊断 | [另一个接口](https://github.com/tookdes/muse-account-manager/blob/19abed8/src-tauri/src/observability.rs#L718-L768)提交用户摘要、经过脱敏函数处理的日志和环境/数量元数据。不同于自动功能计数。 | 删除提交，只保留可手动预览和导出本机的诊断。日志脱敏不等于任何内容都可以公开，分享前请自己检查。 |
| 广告 | [服务端赞助列表](https://github.com/tookdes/muse-account-manager/blob/19abed8/src-tauri/src/welfare.rs#L782-L841)及第三方素材，前端有横幅、侧栏、福利和代理页，[按广告位、赞助 ID 统计曝光](https://github.com/tookdes/muse-account-manager/blob/19abed8/src/main.ts#L5002-L5020)。公告、抽奖、README 自动赞助位与本地账号管理无关。 | 删除获取/显示所需后端、广告福利 IPC、README 自动更新与打包的赞助二维码。自建同步认证、手动外链与广告不是一回事。 |
| 闭源 | [上游发布流水线](https://github.com/tookdes/muse-account-manager/blob/19abed8/.github/workflows/release.yml#L50-L115)在提供相应 secrets 时检出私有仓并执行脚本，部分任务还编译私有 social-bridge。公共工作树自身没有该覆盖层；未取得或审查私有源码，不能声称每个官方安装包都含它。 | 本地构建不读取私有目录、私有命令/构建变量，前端也不扫描隐藏扩展。没有解锁官方 Pro，也不使用不能审计的替代包。 |
| 更新和可替换前端 | [前端热包](https://github.com/tookdes/muse-account-manager/blob/19abed8/src-tauri/src/hot_update.rs)与 [Vite 引导](https://github.com/tookdes/muse-account-manager/blob/19abed8/vite.config.ts)会加载已缓存的远程 UI。上游对热包做签名/哈希校验，这不保证其内容符合本 fork。另有上游安装包升级、版本政策、远程站点适配器。 | 取消热包下载和缓存加载协议；只从应用包加载管理界面，不下载上游安装包，也不取远程适配器。不检查 GitHub Releases 或上游版本策略，也无启动、定时、手动应用更新检查入口。升级仅由用户自行安装同一 fork 的可信构建。保留 WebView2 运行时可用性检查、自建同步的快照版本和本机浏览器伴侣与内置版本配对；它们不查询应用更新服务器。 |

**不该误删：** Muse 登录、配额和用户主动的 Muse 会话本身需要网络。升级时只断开已知的旧版官方云同步域名（ldjx7.dpdns.org、api.diehao.top），不注销 Muse、不删除历史或自建同步配置；旧官方域名的同步配置码也不再接受。用户自己配置的同步、代理或第三方服务并非离线。Windows 的 WebView2 与 iOS 的系统 WebKit 是平台运行时，不在「删掉作者闭源模块」的保证范围。sing-box 有公开源码，上游原桌面脚本从 SagerNet 下载指定版本，它和私有扩展不是同一件事。产品不自动调用作者的营销/统计路径，不意味着 OS、WebView 或登录后打开的 Muse 网站也永远无网络统计。

**界面与数据：** pre–Liquid Glass 的最后版本是 [v0.7.0 / cd2d411](https://github.com/tookdes/muse-account-manager/tree/cd2d411)；[v0.8.0 / 0d37aa0](https://github.com/tookdes/muse-account-manager/commit/0d37aa0)同时引入 SQLite 和新版桌面外观，[86049d6](https://github.com/tookdes/muse-account-manager/commit/86049d6)调整移动端。恢复布局不应退回早期 JSON 存储。本次静态检查不需要读取任一真实账号库。

本地回归：`node --test tests/privacy-boundary.test.mjs`。此检查扫描目标应用源码、CSP 和 Tauri 权限；不是实机抓包、平台签名或来源可重现性的证明。
