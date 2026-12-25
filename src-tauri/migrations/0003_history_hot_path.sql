-- Default history page ordering, including pinned items.
CREATE INDEX idx_clipboard_items_history_order
ON clipboard_items (is_pinned DESC, updated_at DESC, created_at DESC);

-- FTS depends only on search_text and note. Metadata-only updates must not
-- rebuild trigrams; keep NULL transitions and OCR indexing intact.
DROP TRIGGER clipboard_items_au;
CREATE TRIGGER clipboard_items_au
AFTER UPDATE ON clipboard_items
WHEN old.rowid IS NOT new.rowid OR old.search_text IS NOT new.search_text
    OR old.note IS NOT new.note BEGIN
    INSERT INTO clipboard_items_fts(clipboard_items_fts, rowid, search_text, note)
    VALUES ('delete', old.rowid, old.search_text, old.note);
    INSERT INTO clipboard_items_fts(rowid, search_text, note)
    VALUES (new.rowid, new.search_text, new.note);
END;
