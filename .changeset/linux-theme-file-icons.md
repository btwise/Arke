---
default: minor
---

Linux: file type icons now come from the distribution's icon theme, by MIME type (the same pictures the desktop's own file manager shows), instead of Arke's own drawings. The theme is found through the freedesktop XSETTINGS setting (`Net/IconThemeName`, which X11 desktops publish regardless of distribution), then the desktop portal, GSettings, KDE/GTK settings files and Xfce's xsettings, falling back to the desktop's stock theme or any installed theme that has type icons; unknown types fall back to the theme's generic page. Thumbnails still show for pictures and videos where they exist.

<!-- zh-TW -->
Linux：檔案類型圖示改為取自發行版的圖示主題，依 MIME 類型選用（與桌面自帶檔案管理器相同的圖片），不再使用 Arke 自己繪製的圖示。主題會透過 freedesktop 的 XSETTINGS 設定（`Net/IconThemeName`，X11 桌面不分發行版都會發布）尋找，再依序嘗試桌面入口、GSettings、KDE／GTK 設定檔與 Xfce 的 xsettings，最後回退到桌面預設主題或任何已安裝且含類型圖示的主題；未知類型回退到主題的通用空白頁。圖片與影片有縮圖時仍顯示縮圖。

<!-- zh-CN -->
Linux：文件类型图标改为取自发行版的图标主题，按 MIME 类型选择（与桌面自带文件管理器相同的图片），不再使用 Arke 自己绘制的图标。主题先通过 freedesktop 标准的 XSETTINGS 设置（`Net/IconThemeName`，X11 桌面不分发行版都会发布）查找，再依次尝试桌面门户、GSettings、KDE/GTK 设置文件与 Xfce 的 xsettings，最后回退到桌面默认主题或任意一个已安装且含类型图标主题；未知类型回退到主题的通用空白页。图片和视频有缩略图时仍显示缩略图。
