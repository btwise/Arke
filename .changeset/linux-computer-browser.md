---
default: minor
---

Linux: This PC now follows the desktop's computer view: it lists only user volumes (system and data disks, mounted data volumes, Windows and macOS partitions), hides EFI, boot, swap and backup volumes, names volumes the way the desktop does, shows used/total with a usage bar on desktop-style drive cards, and keeps the page in icon view only, and opens a volume's Properties as its mount point's properties (or, unmounted, as a partition facts window), and mounted volumes show their file system and device in Properties. The computer view draws the desktop's own hard disk icon (UKUI theme, GPL-3.0, credited in NOTICE). Unmounted volumes can be opened by double-clicking, mounting through UDisks2 with `lsblk`/`udisksctl`/`pkexec` fallbacks; the sidebar shows the same volumes with their device nodes.

<!-- zh-TW -->
Linux：「此電腦」改為比照桌面預設的電腦檢視：只列出使用者磁碟區（系統盤、資料盤、已掛載資料卷、Windows 與 macOS 分割區），隱藏 EFI、Boot、Swap 與備份卷；名稱、已用／總容量與容量條都比照桌面樣式，並以橫向磁碟卡片顯示，頁面只能使用圖示模式；磁碟區的「內容」在已掛載時開啟其掛載點的內容，未掛載時開啟分割區資訊視窗；已掛載磁碟區的內容會顯示檔案系統與裝置，電腦檢視也改用桌面本身的硬碟圖示（UKUI 主題，GPL-3.0，已於 NOTICE 標註）。連按兩下未掛載分割區會透過 UDisks2 掛載（`lsblk`／`udisksctl`／`pkexec` 為降級方案），側邊欄也顯示同一組分割區與裝置名稱。

<!-- zh-CN -->
Linux：「此电脑」改为参照桌面默认的计算机视图：只列出用户卷（系统盘、数据盘、已挂载数据卷、Windows 与 macOS 分区），隐藏 EFI、Boot、Swap 和备份卷；名称、已用/总容量与容量条都按桌面样式显示，并采用横向磁盘卡片，页面只能使用图标模式；卷的属性在已挂载时打开其挂载点的属性，未挂载时打开分区信息窗口；已挂载卷的属性会显示文件系统和设备，此电脑页也改用桌面本身的磁盘图标（UKUI 主题，GPL-3.0，已在 NOTICE 注明）。双击未挂载分区会通过 UDisks2 挂载（`lsblk`/`udisksctl`/`pkexec` 为降级方案），侧边栏也显示同一组分区与设备名。
