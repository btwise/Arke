---
default: minor
---

Linux: file type icons now come from the distribution's icon theme, by MIME type (the same pictures the desktop's own file manager shows), instead of Arke's own drawings. The theme is found through the desktop portal, GTK/KDE settings, and UKUI's own `org.ukui.style` setting on Kylin; unknown types fall back to the theme's generic page. Thumbnails still show for pictures and videos where they exist.

<!-- zh-TW -->
Linux：檔案類型圖示改為取自發行版的圖示主題，依 MIME 類型選用（與桌面自帶檔案管理器相同的圖片），不再使用 Arke 自己繪製的圖示。主題會透過桌面入口、GTK／KDE 設定以及麒麟 UKUI 的 `org.ukui.style` 設定尋找；未知類型回退到主題的通用空白頁。圖片與影片有縮圖時仍顯示縮圖。

<!-- zh-CN -->
Linux：文件类型图标改为取自发行版的图标主题，按 MIME 类型选择（与桌面自带文件管理器相同的图片），不再使用 Arke 自己绘制的图标。主题通过桌面门户、GTK/KDE 设置以及麒麟 UKUI 的 `org.ukui.style` 设置查找；未知类型回退到主题的通用空白页。图片和视频有缩略图时仍显示缩略图。
