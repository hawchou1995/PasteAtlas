# Roadmap（候选，非发布时间承诺）

- [x] 上游 Rust/Tauri 2 基线、原创品牌/主题、独立数据根、禁用上游更新。
- [ ] M0 Windows CI + 真实 Win11 剪贴板验收：合成中英文本、两字中文检索、切回来源应用粘贴、禁止自粘贴重复、排除应用及敏感标识。
- [x] M1 正则自动归类与历史 HTML 修复已实现于 0.2.0 候选；原生验收仍待完成。
- [ ] M1 常用本地文本转换（包括 TSV/CSV 到 Markdown 表格，JSON 格式化）、离线 OCR。
- [ ] M2 BYOK / OpenAI-compatible / 本地 Ollama，明确用户授权的只读 MCP，脱敏和锁定条目排除。
- [ ] M3 E2EE 自托管 WebDAV / LAN；密钥库、撤销设备、冲突与离线恢复。
- [ ] M4 macOS 与 Linux 真机验证、Wayland 明确降级、签名发布及安全审查。

隐私：严禁使用真实账号密钥、OTP 或公司数据作为测试夹具。不要在 FTS 与日志意外存放锁定内容；只有经审核和显式授权才能将选中内容发送到外部 AI。

## 0.3.0 候选验收

- 主面板直接访问正则规则管理，不重复实现分类逻辑。
- 显式选中一条文本后，预览、摘要、翻译、润色、自定义指令；使用 Magpie 或自己配置的 OpenAI-compatible API，不自动发送历史记录。
- 可选纯本地 MCP 交接：导出到私有文件、10 分钟有效、Node 20+，不启动网络服务或读取历史。见 `integrations/mcp/README.md`。
- 关于页检查更新；签名发布才启用更新下载、默认关闭自动检查、安装需再次确认。见 `docs/release.md`。
- 首先 Windows 候选和真实用户验收；其后 Windows x64、macOS Intel/Apple Silicon 签名 Release。Linux 不在当前支持范围。
- 后续 0.4.x 优先本地加密及自托管 WebDAV 同步，实际版本按兼容性和验收决定。
