# Roadmap（候选，非发布时间承诺）

- [x] 上游 Rust/Tauri 2 基线、原创品牌/主题、独立数据根、禁用上游更新。
- [ ] M0 Windows CI + 真实 Win11 剪贴板验收：合成中英文本、两字中文检索、切回来源应用粘贴、禁止自粘贴重复、排除应用及敏感标识。
- [ ] M1 常用本地文本转换（包括 TSV/CSV 到 Markdown 表格，JSON 格式化）、离线 OCR。
- [ ] M2 BYOK / OpenAI-compatible / 本地 Ollama，明确用户授权的只读 MCP，脱敏和锁定条目排除。
- [ ] M3 E2EE 自托管 WebDAV / LAN；密钥库、撤销设备、冲突与离线恢复。
- [ ] M4 macOS 与 Linux 真机验证、Wayland 明确降级、签名发布及安全审查。

隐私：严禁使用真实账号密钥、OTP 或公司数据作为测试夹具。不要在 FTS 与日志意外存放锁定内容；只有经审核和显式授权才能将选中内容发送到外部 AI。
