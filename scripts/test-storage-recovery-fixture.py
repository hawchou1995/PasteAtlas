"""Synthetic clipboard history for the disposable Windows upgrade/recovery guest."""
import datetime
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import struct
import sys
import zlib

if os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or os.environ.get("RUNNER_OS") != "Windows":
    raise SystemExit("requires a disposable GitHub-hosted Windows runner")

action, root_arg, report_arg = sys.argv[1:]
sandbox = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
root = Path(root_arg).resolve(strict=True)
report = Path(report_arg).resolve()
if not root.is_relative_to(sandbox) or root == sandbox or not report.is_relative_to(sandbox):
    raise SystemExit("fixture must stay within runner temp")

db_path = root / "db" / "clipboard.db"
if not db_path.is_file():
    raise SystemExit("the 0.5.2 application must create the actual schema first")

def sha(data):
    return hashlib.sha256(data).hexdigest()

def png_chunk(kind, content):
    return struct.pack(">I", len(content)) + kind + content + struct.pack(">I", zlib.crc32(kind + content) & 0xffffffff)

image = (b"\x89PNG\r\n\x1a\n" + png_chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 2, 8, 2, 0, 0, 0))
         + png_chunk(b"IDAT", zlib.compress(b"\0\xff\0\0\0\xff\0\0\0\0\xff\xff\xff\xff"))
         + png_chunk(b"IEND", b""))
image_name = sha(image) + ".png"
image_path = root / "resources" / "clipboard-images" / "origin" / image_name[:2] / image_name

# mode=rw refuses to silently create the database if it disappeared.
with sqlite3.connect(db_path.as_uri() + "?mode=rw", uri=True) as db:
    if action == "seed":
        if db.execute("SELECT COUNT(*) FROM clipboard_items").fetchone() != (0,):
            raise RuntimeError("fixture capture should be disabled and history initially empty")
        image_path.parent.mkdir(parents=True, exist_ok=True)
        image_path.write_bytes(image)
        now = datetime.datetime.now(datetime.timezone.utc).isoformat()
        db.execute("INSERT INTO clipboard_groups(id,name,icon,created_at,updated_at) VALUES (?,?,?,?,?)",
                   ("fixture-group", "Synthetic group", "Document", now, now))
        cols = "(id,kind,group_id,content,content_hash,search_text,note,size,width,height,is_pinned,is_favorite,platform,created_at,updated_at)"
        text = "Synthetic retained history \u526a\u8d34\u677f"
        db.execute("INSERT INTO clipboard_items" + cols + " VALUES (" + ",".join("?" for _ in range(15)) + ")",
                   ("fixture-text", "text", "fixture-group", text, sha(text.encode()), text, "synthetic note", len(text.encode()), None, None, 1, 1, "windows", now, now))
        db.execute("INSERT INTO clipboard_items" + cols + " VALUES (" + ",".join("?" for _ in range(15)) + ")",
                   ("fixture-image", "image", None, image_name, sha(image), "synthetic image", None, len(image), 2, 2, 1, 0, "windows", now, now))
        db.commit()
    elif action != "snapshot":
        raise RuntimeError("unknown fixture action")

    assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
    rows = db.execute("SELECT * FROM clipboard_items ORDER BY id").fetchall()
    assert len(rows) == 2
    assert db.execute("SELECT COUNT(*) FROM clipboard_items_fts WHERE clipboard_items_fts MATCH 'synthetic'").fetchone() == (2,)
    assert image_path.read_bytes() == image
    snapshot = {
        "items": rows,
        "groups": db.execute("SELECT * FROM clipboard_groups ORDER BY id").fetchall(),
        "settings_sha256": sha((root / "config" / "settings.json").read_bytes()),
        "identity_sha256": sha((root / ".pasteatlas-storage.json").read_bytes()),
        "image_sha256": sha(image_path.read_bytes()),
        "migrations": [row[0] for row in db.execute("SELECT version FROM _sqlx_migrations ORDER BY version")],
    }
    db.execute("PRAGMA wal_checkpoint(TRUNCATE)")
report.write_text(json.dumps(snapshot, ensure_ascii=True, sort_keys=True, indent=2) + "\n", encoding="utf-8")
print("PASS synthetic history snapshot:", action, report.name)
