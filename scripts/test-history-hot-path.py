import argparse
import sqlite3
import statistics
import time
import unittest
from pathlib import Path

MIGRATIONS = Path(__file__).resolve().parents[1] / "src-tauri" / "migrations"
BASE = ("0001_init.sql", "0002_html_repair.sql")
CHANGE = "0003_history_hot_path.sql"
# Same projection/filter/order as the default Rust history-page query.
FIRST_PAGE = """
SELECT i.id, i.kind, i.sub_kind, i.group_id, i.source_app_id,
       CASE WHEN i.kind='text' THEN '' ELSE i.content END AS content,
       i.content_hash, CASE WHEN i.kind IN ('text','image') THEN NULL ELSE i.search_text END AS search_text,
       i.summary, i.file_types, i.size, i.width, i.height, i.use_count, i.is_favorite,
       i.is_pinned, i.is_sensitive, i.platform, i.note, i.created_at, i.updated_at,
       a.name AS source_app_name, a.icon_file AS source_app_icon_file
FROM clipboard_items AS i LEFT JOIN clipboard_apps AS a ON a.id=i.source_app_id
WHERE 1=1 ORDER BY i.is_pinned DESC, i.updated_at DESC, i.created_at DESC LIMIT 20 OFFSET 0
"""
COUNT = "SELECT COUNT(*) FROM clipboard_items WHERE 1=1"
UPDATE_USE = "UPDATE clipboard_items SET use_count=use_count+1, updated_at=? WHERE id=?"
INSERT = """
INSERT INTO clipboard_items
(id,kind,content,content_hash,search_text,note,summary,is_pinned,platform,created_at,updated_at)
VALUES(?,?,?,?,?,?,?,?,?,?,?)
"""


def populate(count):
    db = sqlite3.connect(":memory:")
    for name in BASE:
        db.executescript((MIGRATIONS / name).read_text(encoding="utf-8-sig"))
    def rows():
        for i in range(count):
            kind = "image" if i % 12 == 0 else "text"
            value = ("synthetic clipboard test entry " + str(i) + " " + "abcdef " * 40)
            yield (str(i), kind, value, str(i), None if kind == "image" else value,
                   None, value[:70], int(i % 173 == 0), "windows",
                   f"{i:012d}", f"{count-i:012d}")
    db.executemany(INSERT, rows())
    db.commit()
    return db


def migrate(db):
    db.executescript((MIGRATIONS / CHANGE).read_text(encoding="utf-8-sig"))


def match(db, text):
    return db.execute("""
        SELECT i.id FROM clipboard_items i JOIN clipboard_items_fts
        ON i.rowid=clipboard_items_fts.rowid WHERE clipboard_items_fts MATCH ?
        ORDER BY i.id
    """, (text,)).fetchall()


class HistoryHotPathTests(unittest.TestCase):
    def test_migration_and_updates_preserve_fts(self):
        with populate(300) as db:
            page = db.execute(FIRST_PAGE).fetchall()
            existing = match(db, "clipboard")
            self.assertGreater(len(existing), 0)
            migrate(db)
            self.assertEqual(db.execute(FIRST_PAGE).fetchall(), page)
            self.assertEqual(match(db, "clipboard"), existing)

            before = db.total_changes
            db.execute(UPDATE_USE, ("999999999999", "1"))
            # Only the item row should change, not any FTS shadow rows.
            self.assertEqual(db.total_changes - before, 1)
            self.assertEqual(match(db, "clipboard"), existing)
            db.execute("UPDATE clipboard_items SET rowid=9999 WHERE id='1'")
            db.commit()
            self.assertEqual(match(db, "clipboard"), existing)

            before = db.total_changes
            db.execute("UPDATE clipboard_items SET note=note, search_text=search_text WHERE id='1'")
            self.assertEqual(db.total_changes - before, 1)

            db.execute("UPDATE clipboard_items SET search_text='optical synthetic' WHERE id='0'")
            self.assertEqual(match(db, "optical"), [("0",)])
            db.execute("UPDATE clipboard_items SET note='new comment' WHERE id='2'")
            self.assertEqual(match(db, "comment"), [("2",)])
            db.execute("UPDATE clipboard_items SET note=NULL WHERE id='2'")
            self.assertEqual(match(db, "comment"), [])
            db.execute("DELETE FROM clipboard_items WHERE id='0'")
            self.assertEqual(match(db, "optical"), [])
            db.execute(INSERT, ("new", "text", "fresh", "new", "fresh sample", None,
                                "fresh sample", 0, "windows", "999999999999", "999999999999"))
            self.assertEqual(match(db, "fresh"), [("new",)])
            db.execute("INSERT INTO clipboard_items_fts(clipboard_items_fts,rank) VALUES('integrity-check',1)")


def median_ms(function, n=30):
    for _ in range(5):
        function()
    measures = []
    for _ in range(n):
        t0 = time.perf_counter_ns()
        function()
        measures.append((time.perf_counter_ns() - t0) / 1e6)
    return statistics.median(measures)


def benchmark(count):
    db = populate(count)
    optimized = sqlite3.connect(":memory:")
    db.backup(optimized)
    before_pages = optimized.execute("PRAGMA page_count").fetchone()[0]
    start = time.perf_counter()
    migrate(optimized)
    migration_ms = (time.perf_counter() - start) * 1000
    added_pages = optimized.execute("PRAGMA page_count").fetchone()[0] - before_pages
    page_size = optimized.execute("PRAGMA page_size").fetchone()[0]
    print(f"synthetic rows={count}, sqlite={sqlite3.sqlite_version}, migration_ms={migration_ms:.2f}, initial_index_growth_KiB={added_pages*page_size/1024:.1f}")
    for label, connection in (("baseline", db), ("optimized", optimized)):
        plan = " | ".join(r[-1] for r in connection.execute("EXPLAIN QUERY PLAN " + FIRST_PAGE))
        query_ms = median_ms(lambda: (connection.execute(FIRST_PAGE).fetchall(),
                                      connection.execute(COUNT).fetchone()))
        def write_batch():
            with connection:
                connection.executemany(UPDATE_USE, ((f"{count+j:012d}", str(j)) for j in range(100)))
        write_ms = median_ms(write_batch, 15)
        n = count
        def insert_batch():
            nonlocal n
            value = "synthetic new clipboard text " + "abcdef " * 40
            with connection:
                connection.executemany(INSERT, (
                    (str(i), "text", value, str(i), value, None, value[:70], 0,
                     "windows", f"{i:012d}", f"{i:012d}") for i in range(n, n+100)
                ))
            n += 100
        insert_ms = median_ms(insert_batch, 15)
        pages = connection.execute("PRAGMA page_count").fetchone()[0]
        page_size = connection.execute("PRAGMA page_size").fetchone()[0]
        print(f"{label}: first_page_and_count_median_ms={query_ms:.4f}; 100_reuses_median_ms={write_ms:.4f}; 100_inserts_median_ms={insert_ms:.4f}; final_database_KiB={pages*page_size/1024:.1f}; plan={plan}")
    db.close()
    optimized.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--benchmark", type=int, metavar="ROWS")
    args = parser.parse_args()
    if args.benchmark:
        benchmark(args.benchmark)
    else:
        unittest.main(argv=[__file__])
