---
default: minor
---

Linux: This PC now follows the desktop's computer view. It lists only user volumes (system and data disks, mounted data volumes, Windows and macOS partitions) and hides EFI, boot, swap and backup volumes; volumes use the desktop's names (System, Data, label or capacity) and desktop-style drive cards with used/total space and a usage bar, drawn with the desktop's own hard disk icon. The page stays in icon view; double-clicking an unmounted volume mounts it through UDisks2 (`lsblk`/`udisksctl`/`pkexec` fallbacks), and the sidebar shows the same volumes with their device nodes.

<!-- zh-TW -->
Linux：「此電腦」改為比照桌面預設的電腦檢視：只列出使用者磁碟區（系統盤、資料盤、已掛載資料卷、Windows 與 macOS 分割區），隱藏 EFI、Boot、Swap 與備份卷；名稱比照桌面（系統盤、資料盤、卷標或容量），並以橫向磁碟卡片顯示已用／總容量與容量條，磁碟圖示採用桌面原版圖示。頁面維持圖示模式；連按兩下未掛載磁碟區會透過 UDisks2 掛載（`lsblk`／`udisksctl`／`pkexec` 為降級方案），側邊欄也顯示同一組磁碟區與裝置名稱。

<!-- zh-CN -->
Linux：「此电脑」改为参照桌面默认的计算机视图：只列出用户卷（系统盘、数据盘、已挂载数据卷、Windows 与 macOS 分区），隐藏 EFI、Boot、Swap 和备份卷；名称沿用桌面规则（系统盘、数据盘、卷标或容量），并以横向磁盘卡片显示已用/总容量和容量条，磁盘图标采用桌面原版图标。页面保持图标模式；双击未挂载卷会通过 UDisks2 挂载（`lsblk`/`udisksctl`/`pkexec` 为降级方案），侧边栏也显示同一组卷和设备名。
