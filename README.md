# Paste3000

> 免费、开源、本地优先的剪贴板工作台 · Free, local-first, open-source. Rust · Tauri 2 · React · SQLite.

Paste3000 (formerly PasteAtlas) is an **independent Apache-2.0 fork of EcoPaste v1.1.0**. The first version adds an original, restrained industrial light/dark theme to its mature clipboard workflow. It is not associated with Hypergryph, Gryphline or Arknights: Endfield. No official game assets are included.

## 明暗主题预览

以下截图为**实际 React UI 使用合成测试记录**在隔离浏览器中渲染（360×600），不读取真实剪贴板，不代表原生安装包已经验收。

| Paper · 明亮纸白 | Graphite · 深色石墨 |
|---|---|
| ![Previous PasteAtlas light theme](docs/screenshots/light.png) | ![Previous PasteAtlas dark theme](docs/screenshots/dark.png) |

## 0.2.0

- 设置 → 自定义分组 → 正则分类规则：本地有序自动分类、启停、优先级、样本预览；新建非敏感文本生效，已有手动分类不覆盖。
- 设置 → 本地数据 → 修复旧版 HTML 误分类：先检查、再确认，可撤销；保留原始 HTML 和记录元数据，不自动更改历史。
- 普通文本重复 HTML 包装的识别修复；窗口路由按需加载，生命周期计时复用异步运行时，重复内容先去重再匹配规则。
- 启动时延和后台资源占用需实机测量；[性能复测方法](docs/performance.md)。CI 安装包不等于正式签名发布。

## 0.1.0 初版

- 沿用上游的多格式系统剪贴板历史、搜索、分组、收藏、置顶、备注、快捷键与原生预览。
- 明亮纸白 / 深色石墨 / 系统跟随三种模式；信号黄强调、直角控件、清晰键盘焦点。
- Paste3000 继承旧 PasteAtlas 应用及数据身份，兼容原备份和升级渠道；不会自动扫描或导入 EcoPaste 数据。
- 不使用上游更新服务或签名密钥。自动更新暂未启用；通过本仓库发布渠道手动升级。
- **尚未实现**离线 OCR、AI Provider、MCP、跨设备同步与 Linux 原生支持；均为后续里程碑，不是当前功能承诺。

默认快捷键 Alt+C 唤起面板，Alt+X 打开设置。默认不接管 Win+V、不自启动、不提权；高置信敏感凭据采集默认关闭。真实剪贴板可能含敏感信息：请按应用禁用采集，并勿把密码保存进普通历史。

## Build from source

Prerequisites: Windows 10/11 or macOS with native build tools, Rust toolchain from rust-toolchain.toml, Node 22+, pnpm 10.33.1.

    pnpm install --frozen-lockfile --ignore-scripts
    pnpm tsc
    pnpm build
    pnpm test:routes
    cargo test --locked --manifest-path src-tauri/Cargo.toml
    pnpm tauri dev
    pnpm tauri build

The Windows CI workflow builds an unsigned NSIS installer if successfully completed. macOS and Windows actual desktop acceptance remain separate from CI. Linux is not claimed as supported.

## Architecture

- React / Ant Design / UnoCSS: UI only, design tokens in src/styles/industrialTheme.ts.
- Rust / Tauri / SQLite: platform capture, search, storage, commands, native paste and encrypted backups inherited from EcoPaste.
- Future: independent local OCR, opt-in AI adapters (own keys / local models), read-only scoped MCP, encrypted self-hosted sync and native Linux adapters.

See [DESIGN.md](DESIGN.md), [ROADMAP.md](ROADMAP.md) and [validation notes](docs/validation.md). To preview only the UI: run pnpm dev:vite and visit /theme-preview.html?theme=light (or dark); this development-only route mocks all IPC and uses synthetic data.

## Credit & license

Original upstream: [ayangweb/EcoPaste v1.1.0](https://github.com/ayangweb/EcoPaste/tree/v1.1.0), commit 175126926ea89a2165cc85def0309cd5d27e744d. Copyright 2026 ayangweb. Original code retains Apache-2.0 terms; Paste3000 changes are also Apache-2.0. Git history and LICENSE preserve upstream attribution. Visual references were independently interpreted; trademarks are the property of their respective owners.

## AI and MCP (0.3.0 candidate)

On a non-sensitive text card, choose **AI**, review the complete bounded plain-text input, choose a model and action, then explicitly submit. Magpie (`http://127.0.0.1:3425/v1`) or a user-provided OpenAI-compatible HTTPS API is supported. API keys are not persisted. Results are previewed; copy is explicit. Optional [local MCP handoff](integrations/mcp/README.md) exports only the selected text to a user-chosen file for a Node 20+ stdio adapter. No history search or network listener. [Signed updates and release process](docs/release.md) - unsigned candidates cannot install updates.
