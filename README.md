# Steam 分组助手（steam-grouper）

本地运行的 Steam 分组工具：读取你拥有的游戏、游玩时长和本地已有收藏分组，为新游戏和还没审视过的已分组游戏给出分组建议。**只读，不写回 Steam**，按建议手动拖分组即可。

- **新游戏**：不在任何分组里的游戏（含家庭共享库）每轮扫描都会列出，直到被分组或在卡片上「忽略」。
- **首次审视**：已在分组里的游戏只提一次建议（保留当前分组 / 换到更合适的现有分组 / 新建分组），点「已看过」后归档。当前分组不是默认答案；新分组名会沿用你现有分组的命名规律。
- **分组总览**：按名称排序展示每个分组与分类描述；可填写预期，让大模型给出组名建议并重新分类组内游戏。分组里已不在库存的残留条目单独列出，不计入统计。
- **两种引擎**：大模型（OpenAI 兼容接口，可自定义服务商 / 模型 / 提示词）或本地标签规则（免费、不联网）。

## 界面预览

![新游戏与分组建议](docs/preview-new.png)

| 首次审视：保留、换组或建议新分组 | 分组总览：描述、组内游戏与按预期重新分类 |
| --- | --- |
| ![首次审视](docs/preview-grouped.png) | ![分组总览](docs/preview-overview.png) |

> 截图使用演示数据，不含个人库存与密钥。

## 快速开始（Windows）

> **从 GitHub 下载 ZIP 的话**：解压前先右键 ZIP →「属性」→ 勾选底部的「解除锁定」→ 确定。否则 Windows 会给文件打上「来自网络」的标记，首次运行会弹出「未知发布者」安全警告，并可能因脚本未签名被系统拦住。已经解压过的话，在工具目录打开 PowerShell 执行一次 `Get-ChildItem -Recurse | Unblock-File` 也能去掉（用 `git clone` 没有这个问题）。

1. **启动**：右键 `launcher.ps1` →「使用 PowerShell 运行」。
   - 程序在后台启动，几秒后自动打开 `http://127.0.0.1:5178`（端口被别的程序占用时自动顺延到 5179…）；本目录已在运行时再操作只会打开页面。同一台电脑上的另一份拷贝互不干扰。
   - 首次运行自动安装依赖（需联网）：首次会保留几秒控制台窗口显示「正在安装依赖」，装完自动隐藏。需要 Node.js 22+（会在 PATH、`Program Files\nodejs` 等处自动查找）；失败会弹窗显示日志尾部，详见 `data\launcher.log`、`data\launcher.err.log`、`data\install.log`。
   - 直接双击 `launcher.ps1` 只会用记事本打开，不会启动。
   - 系统策略禁用 PowerShell 时可用 `start.bat` 兜底（会保留控制台窗口，关闭即停）。
2. 在「设置」里填写 SteamID64、Steam Web API Key（[申请地址](https://steamcommunity.com/dev/apikey)）、大模型接口（或选「标签规则」），测试连接后保存。
   - Steam 隐私设置需把「游戏详情」设为公开并取消「总游戏时间设为私密」，否则读到的游戏数为 0。
3. **完全退出 Steam**（托盘图标右键 → 退出）后点右上角「扫描并生成建议」。
4. 按建议在 Steam 里手动把游戏拖进分组。

## 启动与停止

| 操作 | 做法 |
| --- | --- |
| 启动 | 右键 `launcher.ps1` →「使用 PowerShell 运行」；或命令行 `powershell -NoProfile -ExecutionPolicy Bypass -File launcher.ps1` |
| 停止 | 页面右上角「退出程序」；或 `launcher.ps1 -Stop` |
| 备用 / 排错 | `start.bat`（保留控制台窗口）；日志在 `data\launcher.log`、`data\launcher.err.log` |

非 Windows：`npm install && node server/index.js`（代码含 macOS / Linux 的 Steam 路径，仅在 Windows 上实测）。

## 页面说明

| 页面 | 内容 |
| --- | --- |
| 新游戏 | 未分组的游戏（含家庭库，带「家庭库」标签），卡片可改建议分组、可「忽略」 |
| 首次审视 | 已分组但未审视过的游戏，只提示一次 |
| 分组总览 | 按名称排序的分组卡片 + 分类描述；可写预期重新分类，可展开残留条目名单 |
| 历史记录 | 每次扫描的引擎、数量、备注（最多 40 条） |
| 设置 | Steam 连接、引擎与提示词、扫描参数、已忽略游戏、数据重置、家庭共享库令牌 |
| 顶栏 | Steam 状态、退出程序、扫描并生成建议 |

## 说明

- **扫描前必须完全退出 Steam**：Steam 运行时分组文件仍在写入，退出后读到的才完整。分组只读自 `userdata\<账户ID>\config\cloudstorage\cloud-storage-namespace-1.json`（旧版回退 `htmlcache` 的 LevelDB 副本），不修改原文件。
- **首次审视上限**：每轮默认最多 20 款（设置可调），排不下的顺延；新游戏不受限。
- **已忽略的游戏**：库存来自 `GetOwnedGames`，已移除库但许可证未撤销的 Playtest / 试玩版仍会出现，点卡片「忽略」即可，之后不再提示，可在「设置 → 数据」恢复。
- **家庭共享库**：需在「设置 → 家庭共享库」填入网页登录令牌 `access_token`（登录 store.steampowered.com 后 Cookie `steamLoginSecure` 中 `||` 后的 JWT，约 24 小时有效，Web API Key 无效）。共享给你且当前可玩的游戏会并入库存并标「家庭库」；令牌过期或接口失败时沿用上次缓存并在顶部提示。
- **残留条目**：分组里已不在账户库存的 appid 不计入款数、不参与建议。彻底清理需在 Steam 里删除 / 解散该收藏，再按现有游戏重建同名收藏（程序不改动 Steam）。
- **隐私**：设置与记录只存在本机 `data/`（不入库）；生成建议 / 描述 / 分析时会把游戏名称、标签、简介和分组名发给你配置的大模型接口，标签规则引擎不发送。

## 常见问题

- **弹出「未知发布者」/ 提示「未对文件进行数字签名，无法运行」**：文件是下载的 ZIP 解压出来的，带了网络标记。右键 ZIP → 属性 → 勾选「解除锁定」后重新解压；或对已解压目录执行 `Get-ChildItem -Recurse | Unblock-File`。程序成功运行一次后也会自动清掉目录里所有文件的该标记。
- **提示 Steam 正在运行**：从托盘完全退出 Steam，程序每 4 秒检测一次，通过后自动继续。
- **测试连接读到 0 款游戏**：核对 SteamID64（17 位）、API Key 与隐私设置。
- **大模型输出解析失败**：程序会自动重试一次；频繁失败可换模型或改用「标签规则」。
- **想重新来一遍**：设置 → 数据 →「清除首次审视记录」/「清空全部建议与历史」。
- **改了设置或提示词没生效**：改完要点「保存设置」；用页面按钮退出会丢掉未保存的修改。
- **家庭库游戏没出现**：确认令牌已填且未过期（可点「测试家庭库令牌」），更新后重新扫描。

## 开发

```
server/index.js          HTTP 服务与接口（127.0.0.1:5178）
server/scan.js           扫描编排
server/planner.js        状态机：新游戏 / 首次审视 / 归档
server/engine.js         大模型调用与解析、标签规则引擎
server/suggest-runner.js 批量建议、纠偏与兜底
server/naming.js         现有分组命名规律归纳与新组名校验
server/overview.js       分组总览：描述与按预期重新分类
server/steam.js          分组读取、Steam Web API、进程检测
server/family.js         家庭共享库
server/appnames.js       残留 appid 名称解析
server/metadata.js       商店资料与 SteamSpy 标签缓存
server/store.js          配置与数据存储（`data/config.json`、`data/db.json`）
server/state.js          前端状态聚合
public/                  前端单页（原生 JS / CSS，无构建步骤）
launcher.ps1             启动 / 停止入口
start.bat                备用入口
test/                    单元测试（node --test）
```

- 测试：`npm test`
- 环境变量：`SG_PORT`（默认 5178）、`SG_DATA_DIR`、`SG_LEVELDB_PATH`、`SG_NO_OPEN=1`、`SG_ALLOW_STEAM_RUNNING=1`、`SG_STEAM_API_BASE`（测试用）
