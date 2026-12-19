## 下载与使用

1. 下载 `steam-grouper-portable-v*.zip`；解压前先右键 ZIP →「属性」→ 勾选「解除锁定」。
2. 解压后右键 `launcher.ps1` →「使用 PowerShell 运行」。包内已内置 Node.js 22 运行时（`runtime\`）与生产依赖，无需另装 Node.js。
3. 浏览器会自动打开 `http://127.0.0.1:5178`，按页面引导填写 SteamID64、Steam Web API Key 与大模型配置（或选择「标签规则」引擎）。
4. 配置、备份与记录只保存在工具目录的 `data\` 下，不会上传。

## 注意

- 仅支持 Windows x64。
- 扫描与写入前请完全退出 Steam（托盘图标右键 → 退出）。
- 校验下载文件：在同目录 PowerShell 执行 `Get-FileHash .\steam-grouper-portable-v*.zip -Algorithm SHA256`，与附件 `*.zip.sha256` 中的值对照。
- 更多功能与排错说明见仓库 README。
