---
default: patch
---

An update that can't be installed no longer leaves the PC without Arke, where no folder opened: the version from before comes back and starts again, and if even that can't be done, File Explorer opens folders. The installer's log is kept in `%LOCALAPPDATA%\Arke\setup-failed.log` (#1723)

<!-- zh-TW -->
更新裝不進去時，不會再變成 Arke 消失、所有資料夾都打不開：會放回原本的版本並重新啟動；連原本的版本都放不回去時，資料夾改由檔案總管開啟。安裝紀錄會留在 `%LOCALAPPDATA%\Arke\setup-failed.log` (#1723)

<!-- zh-CN -->
更新装不进去时，不会再变成 Arke 消失、所有文件夹都打不开：会放回原来的版本并重新启动；连原来的版本都放不回去时，文件夹改由资源管理器打开。安装日志会留在 `%LOCALAPPDATA%\Arke\setup-failed.log` (#1723)
