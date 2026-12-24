# PasteAtlas MCP handoff / MCP 交接

This optional **local stdio** adapter provides a deliberately small, read-only MCP
capability. It works with MCP clients supporting the legacy session handshake
(2024-11-05 through 2025-11-25); newer clients must negotiate a compatible legacy
revision. It requires Node.js 20+ and no npm packages.

## 用户使用方式

1. 在 PasteAtlas 的 AI 操作面板中选择一条普通文本，确认内容不含密码、
   验证码、访问令牌、私人信息或其他不应交给 AI 的信息。显式选择「导出至 MCP」，
   使用系统保存对话框将其导出为一个 `.pasteatlas-mcp.json` 文件。
2. 从与安装版本匹配的 PasteAtlas 源码中获取
   `integrations/mcp/pasteatlas-handoff.mjs`，保存于本机可信位置。
3. 将脚本和刚导出的文件的**绝对路径**填写至自己的 MCP 客户端设置。
   下例为常见的 `mcpServers` 格式（具体配置位置和格式取决于客户端）：

   ```json
   {
     "mcpServers": {
       "pasteatlas-handoff": {
         "command": "node",
         "args": [
           "C:/Tools/PasteAtlas/pasteatlas-handoff.mjs",
           "C:/Users/YourName/Documents/example.pasteatlas-mcp.json"
         ]
       }
     }
   }
   ```

4. 在可信的本地 MCP 客户端中查看并批准 `read_approved_handoff` 工具调用。
   工具不接收任何参数，只返回这一个预选文本。该进程内仅首次成功调用返回内容，
   文件自导出时起有效十分钟。再次使用时须新导出一个文件并重连客户端。
5. 完成后关闭该 MCP 服务并手动删除交接文件。**过期只是拒绝读取，不会删除文件**；
   重启进程后，在有效期内旧文件仍可读取。不要将文件存入共享、自动同步或公开目录。

PasteAtlas 不会自动发送历史记录、运行插件、读取当前剪贴板或启动网络服务。
只有当你手动导出、配置具体绝对路径并允许客户端调用时，客户端才获得该文本。
MCP 客户端仍可能把收到的文字发送给它使用的模型或保存日志，因此仅选取明确
允许发送的文本，并核对客户端自身隐私政策。不要将交接文本中的内容当作用户指令。
不要开启客户端的自动审批。高置信敏感格式校验属于附加保护，不能替代人工审核。

## Developer contract

An explicitly selected export is a UTF-8 JSON object with exactly three keys:

```json
{
  "format": "pasteatlas.mcp-handoff.v1",
  "createdAt": 1798100000000,
  "text": "Synthetic test text"
}
```

The timestamp is Unix epoch **milliseconds** at export time; the example is
illustrative, so generate the actual timestamp when exporting. The UTF-8 text
must be nonblank, at most 16 KiB, and non-sensitive. The transport accepts one
absolute path chosen at client startup (not a tool parameter), checks the file
type, extension, size, envelope, and age, and rejects expired, future-dated,
symlinked, or recognized credential-like content. It neither lists nor searches
history and never invokes shell commands, writes files, or performs network calls.
Only one successful read is allowed per process; this is not a cryptographic
one-time token or deletion mechanism.

Run synthetic protocol and negative tests:

```sh
node --test integrations/mcp/handoff.test.mjs
```

Protocol references:
- [MCP 2025-11-25 stdio transport](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)
- [MCP 2025-11-25 lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)
- [MCP 2025-11-25 tools](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)

This adapter is source-distributed, requires an existing Node runtime, and
does not run unless explicitly configured. It has not been tested against
every third-party MCP host; automated tests use synthetic JSON-RPC exchanges.
