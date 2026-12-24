CREATE TABLE clipboard_html_repairs (
    item_id TEXT PRIMARY KEY REFERENCES clipboard_items(id) ON DELETE CASCADE,
    original_content TEXT NOT NULL,
    original_hash TEXT NOT NULL,
    original_size INTEGER,
    repaired_hash TEXT NOT NULL
);
