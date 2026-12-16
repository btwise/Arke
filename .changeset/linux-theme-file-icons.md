---
default: minor
---

Linux: file type icons now come from the distribution's icon theme, by MIME type (the same pictures the desktop's own file manager shows), instead of Arke's own drawings. The theme is found through each desktop's own setting — KDE's `kdeglobals`, UKUI's `org.ukui.style`, Deepin's `com.deepin.dde.appearance`, GNOME/Ubuntu's portal or GSettings, Cinnamon/MATE GSettings, Xfce's xsettings, GTK's settings file — with each distribution's usual icon theme as fallback; unknown types fall back to the theme's generic page. Thumbnails still show for pictures and videos where they exist.

<!-- zh-TW -->
Linux：檔案類型圖示改為取自發行版的圖示主題，依 MIME 類型選用（與桌面自帶檔案管理器相同的圖片），不再使用 Arke 自己繪製的圖示。主題會透過各桌面自己的設定尋找——KDE 的 `kdeglobals`、麒麟 UKUI 的 `org.ukui.style`、Deepin 的 `com.deepin.dde.appearance`、GNOME／Ubuntu 的入口或 GSettings、Cinnamon／MATE 的 GSettings、Xfce 的 xsettings、GTK 設定檔——並以各發行版常用圖示主題作回退；未知類型回退到主題的通用空白頁。圖片與影片有縮圖時仍顯示縮圖。

<!-- zh-CN -->
Linux：文件类型图标改为取自发行版的图标主题，按 MIME 类型选择（与桌面自带文件管理器相同的图片），不再使用 Arke 自己绘制的图标。主题通过各桌面自己的设置查找——KDE 的 `kdeglobals`、麒麟 UKUI 的 `org.ukui.style`、Deepin 的 `com.deepin.dde.appearance`、GNOME/Ubuntu 的门户或 GSettings、Cinnamon/MATE 的 GSettings、Xfce 的 xsettings、GTK 设置文件——并以各发行版常用的图标主题作为回退；未知类型回退到主题的通用空白页。图片和视频有缩略图时仍显示缩略图。
