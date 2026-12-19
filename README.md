# Steam 分组助手（steam-grouper）

本地运行的 Steam 分组工具：读取拥有的游戏、游玩时长与现有收藏分组，为新游戏和未审视过的已分组游戏给出建议；确认后一键写入 Steam 分组，也可按自定义规则重置现有分组并重新分组全部游戏。写入前自动备份，可撤销。

## 功能

- **待处理**：所有等你决定的游戏都在这一页，分两块——**未分组的新游戏**（含家庭共享库，每轮扫描都会列出直到被分组或忽略）和**已分组 · 首次审视**（已在分组里、只提一次建议）。卡片上的建议分组可以直接改成其他现有分组或新分组名后再采用；也可以勾选卡片左下角「选择」，用「采用所选（N）」只处理挑出来的几款。
- **分组总览**：按名称展示分组与分类描述；可填写预期，让大模型建议组名并重新分类组内游戏；已不在库存的残留条目单独列出，不计入统计。
- **自动分组**：按你写的分组规则重新设计整套分组并分配全部游戏，先出方案预览，确认后才写入；仅大模型引擎可用。
- **记录与备份**：每次写入前的备份都在这里，可整体回退，也可只撤销某一次「采用建议」或某一次「按规则重置」；同页有写入记录与扫描历史。
- **两种引擎**：大模型（OpenAI 兼容接口，可自定义服务商 / 模型 / 提示词；生成前显示调用次数与 token 粗估）或本地标签规则（免费、不联网）。

## 界面预览

![待处理：新游戏与可改的建议分组（演示数据）](docs/preview-pending.png)

| 待处理 · 已分组首次审视 | 分组总览：描述、组内游戏与按预期重新分类 |
| --- | --- |
| ![首次审视](docs/preview-pending-grouped.png) | ![分组总览](docs/preview-overview.png) |

![自动分组：规则与方案预览（含调用量粗估）](docs/preview-auto.png)

> 截图使用演示数据，不含个人库存与密钥。

## 快速开始（Windows）

> 从 GitHub 下载 ZIP 的话，解压前先右键 ZIP →「属性」→ 勾选「解除锁定」。已经解压过可在工具目录打开 PowerShell 执行一次 `Get-ChildItem -Recurse | Unblock-File`（`git clone` 无此问题）。

1. **启动**：右键 `launcher.ps1` →「使用 PowerShell 运行」。
   - 程序在后台启动并打开 `http://127.0.0.1:5178`（端口被占用时自动顺延）；本目录已在运行时只打开页面。
   - 首次运行自动安装依赖（需联网，要求 Node.js 22+）。失败会弹窗，日志在 `data\launcher.log`、`data\launcher.err.log`、`data\install.log`；每次启动会把上一次的日志滚动为 `data\launcher.prev*.log`。
   - 直接双击 `launcher.ps1` 只会用记事本打开。系统禁用 PowerShell 时可用 `start.bat`（保留控制台窗口）。
2. **设置**：填写 SteamID64、[Steam Web API Key](https://steamcommunity.com/dev/apikey)、大模型接口（或选「标签规则」），测试后保存。Steam 隐私需把「游戏详情」设为公开并取消「总游戏时长」私密，否则读到 0 款。
3. **扫描**：完全退出 Steam（托盘图标右键 → 退出）后点右上角「扫描并生成建议」；耗时较长时可点进度条右侧「取消任务」中止。
4. **写入**：在「待处理」里点卡片上的「采用并写入 / 采用并移动」（或「全部采用」/ 勾选后「采用所选」）；整体重排到「自动分组」写规则 →「生成分组方案」→ 预览 →「确认写入 Steam」。

## 启动与停止

| 操作 | 做法 |
| --- | --- |
| 启动 | 右键 `launcher.ps1` →「使用 PowerShell 运行」；或命令行 `powershell -NoProfile -ExecutionPolicy Bypass -File launcher.ps1` |
| 停止 | 页面右上角「退出程序」；或 `launcher.ps1 -Stop` |
| 备用 / 排错 | `start.bat`（保留控制台窗口）；日志在 `data\launcher.log`、`data\launcher.err.log`（上次运行在 `data\launcher.prev*.log`） |

非 Windows：`npm install && node server/index.js`（代码含 macOS / Linux 的 Steam 路径，仅在 Windows 上实测）。

## 说明

- **扫描与写入前都要完全退出 Steam**：扫描读 `userdata\<账户ID>\config\cloudstorage\cloud-storage-namespace-1.json`（旧版回退 `htmlcache` 的 LevelDB 副本）；写入也写这份云存储文件，Steam 运行中会拒绝并提示。旧版 `htmlcache` 只读，无法写入。
- **写入安全**：只改自定义收藏集（`user-collections.*`），`favorite`、`hidden`、旧标签、动态收藏集等其它数据原样保留。写前把原文件备份到 `data/backups/steam-<时间>/`（保留最近 12 份），写入采用临时文件 + 原子替换，写完回读校验，失败自动回滚；删除分组用墓碑标记，Steam 同步后消失。
- **两种恢复方式**（「记录与备份」页）：**只撤销这次**针对单次「采用建议」或单次「按规则重置」——前者只把那次写入的游戏移回原分组（之后的采用 / 撤销保持不动，对应建议回到待办，那次新建且空掉的分组一并删除），后者把分组恢复为重置前的状态并还原当时的建议、首次审视与分类描述记录；如果之后又做过整组写入 / 恢复，就只能整体回退。**整体回退**恢复到某份备份的完整状态，此后的改动一起回退。两者执行前都会先备份当前状态。
- **调用量粗估**：待处理页与自动分组页会按当前游戏数、批大小和已有建议粗估大模型调用次数与 token（只计量级，重试与输出长度另计，实际以服务商账单为准）；标签规则引擎恒为 0。
- **任务可取消**：扫描、分组总览分析、生成分组方案进行中，进度条右侧出现「取消任务」，会中止正在等待的大模型请求并在下一个检查点停止；已完成的进度保留。
- **本地接口防护**：服务只监听 `127.0.0.1`，只接受 `127.0.0.1 / localhost / [::1]` 的 Host；所有写请求必须带页面启动时取得的随机令牌 `X-SG-Token`、JSON 请求体且同源，其它网页无法借浏览器调用（采用建议、恢复备份、退出程序等）。
- **设置导出 / 导入**（「设置 → 导出 / 导入设置」）：导出文件不包含 SteamID64、Steam API Key、大模型 API Key、家庭库令牌；导入时这些字段为空会保留当前已填的值，其余设置按文件覆盖；不改动本地分组与记录。
- **代理**：默认使用 Windows 系统代理（`launcher.ps1` 启动时传入；直接 `node server/index.js` 也会尝试读取）；也可在「设置 → Steam 连接 → 网络代理」填 `http://127.0.0.1:7890` 这类 HTTP/HTTPS 代理，或填 `direct` 强制直连。Steam API、家庭库、商店资料遇到超时 / 网络错误 / 429 / 5xx 自动重试。不支持 SOCKS 和 PAC。
- **按规则重新分组**（仅大模型引擎）：会整组替换现有自定义分组；方案生成后若库存或分组变化会拒绝写入，需重新生成。
- **分组命名**：新组沿用现有分组的语言、大小写、连接符与编号前缀（如现有 `05 | Action Adventure`，新组接着编号）。识别现有分组时忽略编号前缀、大小写与多余空白，因此模型漏写编号也会归入对应现有分组。
- **忽略名单**：默认「收藏夹、已隐藏」，不参与建议与重分组，写入时原样保留。每轮「首次审视」默认最多 20 款（设置可调），排不下的顺延；新游戏不受限。
- **已忽略的游戏**：已移除库但许可证未撤销的试玩版仍会出现在库存里，点卡片「忽略」后不再提示，可在「设置 → 已忽略的游戏」恢复。
- **家庭共享库**：在「设置 → 家庭共享库」填 `access_token`（登录 store.steampowered.com 后 Cookie `steamLoginSecure` 中 `||` 后的 JWT，约 24 小时有效；Web API Key 无效）。共享且当前可玩的游戏会并入库存并标「家庭库」；令牌过期或接口失败时沿用上次缓存并提示。
- **残留条目**：分组里已不在库存的 appid 不计入款数、不参与建议；彻底清理需在 Steam 里删除并重建该收藏（或由按规则重新分组替换掉）。
- **隐私**：设置、备份与记录只在本机 `data/`（不入库）；生成建议 / 描述 / 分析 / 重分组方案时，会把游戏名称、标签、简介、分组名和规则发给你配置的大模型接口；标签规则引擎不发送。

## 常见问题

- **弹出「未知发布者」/ 提示未签名无法运行**：文件带网络标记，按上方「快速开始」里的解除锁定方法处理即可；程序成功运行一次后也会自动清掉目录内文件的标记。
- **提示 Steam 正在运行**：从托盘完全退出 Steam；扫描时每 4 秒检测一次，通过后自动继续，写入时退出后再点一次即可。
- **测试连接读到 0 款游戏**：核对 SteamID64（17 位）、API Key 与隐私设置。
- **Steam API 超时 / 经常失败**：确认代理软件已开，或到「设置 → Steam 连接 → 网络代理」手动填代理地址并点「测试 Steam 连接」验证。
- **大模型输出解析失败**：程序自动重试一次；频繁失败可换模型或改用「标签规则」。
- **想重新来一遍**：设置 → 重置本地数据（只清本地记录，不动 Steam 分组）；要恢复 Steam 分组去「记录与备份」页。
- **改了设置没生效**：改完要点「保存设置」；用页面按钮退出会丢掉未保存的修改（有未保存修改时关闭 / 刷新页面会先提示）。

## 开发

```
server/index.js          HTTP 服务与接口（127.0.0.1:5178）
server/security.js       本地接口防护（Host / Origin / 令牌校验，纯函数）
server/jobs.js           后台任务（单并发、进度、取消、错误码）
server/estimate.js       大模型调用次数与 token 粗估（纯函数）
server/config-io.js      设置导出脱敏 / 导入合并（纯函数）
server/scan.js           扫描编排
server/planner.js        状态机：新游戏 / 首次审视 / 归档
server/engine.js         大模型调用与解析、标签规则引擎
server/suggest-runner.js 批量建议、纠偏与兜底
server/naming.js         分组命名规律归纳与新组名校验
server/overview.js       分组总览：描述与按预期重新分类
server/steam.js          分组读取、Steam Web API、进程检测
server/collection-format.js 云存储收藏集格式解析、写入计划与回读校验（纯函数）
server/steam-write.js    写入 Steam：备份、原子写、校验回滚、恢复
server/backups.js        备份目录管理（data/backups/）
server/apply.js          把已有建议写入 Steam（采用 / 全部采用 / 采用所选 / 手动改分组）
server/undo.js           只撤销某一次「采用建议」或「按规则重置」
server/regroup-plan.js   按规则重新分组：提示词、解析校验、成员分配与兜底
server/regroup.js        按规则重新分组：后台任务、规则保存、写入与恢复
server/family.js         家庭共享库
server/net.js            外网请求：代理检测与超时重试
server/appnames.js       残留 appid 名称解析
server/metadata.js       商店资料与 SteamSpy 标签缓存
server/store.js          配置与数据存储（data/config.json、data/db.json）
server/state.js          前端状态聚合（含调用量粗估）
public/index.html        单页结构
public/js/core.js        工具、共享状态、接口请求（自动带令牌并在服务重启后重试）
public/js/view.js        全部渲染与设置表单填充
public/js/actions.js     扫描 / 任务轮询与取消 / 采用 / 撤销 / 设置保存与导入导出
public/js/main.js        事件绑定与启动入口（原生 ES module，无构建步骤）
launcher.ps1             启动 / 停止入口
start.bat                备用入口
test/                    单元测试（npm test）与端到端冒烟（npm run e2e）
.github/workflows/       CI（测试 + 冒烟）与 Release 便携包（打 v* 标签）
```

- 测试：`npm test`（`node --test test/*.test.mjs`）
- 端到端冒烟：`npm run e2e`（假 Steam 目录 + 无头 Edge/Chrome；找不到浏览器时只跑接口部分）
- 环境变量：`SG_PORT`（默认 5178）、`SG_DATA_DIR`、`SG_STEAM_PATH`、`SG_LEVELDB_PATH`、`SG_PROXY`（HTTP 代理，优先于自动检测）、`SG_NO_OPEN=1`、`SG_ALLOW_STEAM_RUNNING=1`、`SG_STEAM_API_BASE`（测试用）
