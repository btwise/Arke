---
default: minor
---

Linux: This PC opens a partition browser listing every local volume with its size, label, device name and mount state; double-click an unmounted partition to mount it with the desktop's disk service (UDisks2, with `lsblk`/`udisksctl`/`pkexec` fallbacks), and sidebar drives now show their device nodes.

<!-- zh-TW -->
Linux：「此電腦」現在會開啟磁碟分割區總覽，列出本機所有磁碟區及其大小、標籤、裝置名稱與掛載狀態；連按兩下未掛載的分割區即可透過桌面磁碟服務掛載（UDisks2，並支援 `lsblk`／`udisksctl`／`pkexec` 降級），側邊欄磁碟也會顯示裝置名稱。

<!-- zh-CN -->
Linux：「此电脑」现在打开分区总览，列出本机所有卷及其大小、卷标、设备名和挂载状态；双击未挂载分区会通过桌面磁盘服务挂载（UDisks2，并支持 `lsblk`/`udisksctl`/`pkexec` 降级），侧边栏磁盘也会显示设备名。
