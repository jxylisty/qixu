# 栖序 Qixu

栖序（Qixu）是一款本地优先的 Windows 桌面文件管理与分析工具，帮助你浏览文件、了解磁盘空间占用，并发现重复内容和可供复核的整理建议。索引和分析在本机完成，应用不会自动移动或删除原始文件。

## 功能

- 浏览文件夹、搜索文件，并预览常见图片、文本和 PDF 文件。
- 扫描文件与文件夹，查看空间分布、较大项目和空文件夹。
- 比对同大小文件的 BLAKE3 摘要，查找内容重复的文件。
- 根据索引结果生成整理建议；所有文件变更由你自行决定。

## 开发

### 环境要求

- Node.js 24 或更高版本
- Rust stable 工具链
- Windows 桌面开发环境（Microsoft C++ Build Tools 和 WebView2）

### 启动

```powershell
npm ci
npm run desktop
```

### 构建前端

```powershell
npm run build
```

## 技术栈

- React、TypeScript、Vite
- Tauri 2、Rust
- SQLite（本地索引与扫描记录）

## 状态

当前版本为早期开发版本（0.1.0）。功能和界面仍在持续调整中。

## 许可证

本项目采用 MIT License，详见 [LICENSE](LICENSE)。

