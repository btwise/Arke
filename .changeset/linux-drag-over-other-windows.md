---
default: minor
---

Linux: when files or a tab are dragged over another program's window that sits on top of Arke — such as Filee's quick-drag ring or an always-on-top launcher toolbar — the release now counts as outside Arke, so the files or tab are handed to that window instead of being dropped back into Arke. The window under the pointer is checked through X11 on every mouse move, over a connection kept for the drag so dragging stays smooth.

<!-- zh-TW -->
Linux：拖曳檔案或分頁到疊在 Arke 上方的其他程式視窗時——例如 Filee 的快捷拖曳圓環或置頂的啟動工具列——放開後現在會視為在 Arke 之外，讓檔案或分頁交給該視窗，而不是又放回 Arke 裡。每次滑鼠移動都會透過 X11 查詢指標下的視窗，連線在拖曳期間重複使用，拖曳保持順暢。

<!-- zh-CN -->
Linux：将文件或标签页拖到叠在 Arke 上方的其他程序窗口上时——例如 Filee 的快捷拖拽圆环或置顶的启动工具栏——松开后现在会视为在 Arke 之外，让文件或标签页交给该窗口，而不是又放回 Arke 里。每次鼠标移动都会通过 X11 查询指针下的窗口，连接在拖拽期间复用，拖拽保持流畅。
