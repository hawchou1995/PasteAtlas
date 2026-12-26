#!/usr/bin/env python3
"""Pure contract/negative tests for test-native-browser-guest.py.

Stdlib only: runs without Playwright, Win32 GUI, clipboard access, or network.
"""
import ast
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True

GUEST_PATH = Path(__file__).with_name("test-native-browser-guest.py")
spec = importlib.util.spec_from_file_location("native_browser_guest", GUEST_PATH)
guest = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guest)


def valid_html_info():
    return {
        "paragraphCount": 1,
        "elementTags": ["P", "STRONG"],
        "text": guest.EXPECTED_HTML_TEXT,
        "paragraphText": guest.EXPECTED_HTML_TEXT,
        "display": "block",
        "marginTop": "16px",
        "marginBottom": "16px",
        "fontSize": "16px",
        "fontWeight": "700",
    }


def valid_image_info():
    return {
        "imageCount": 1,
        "width": 2,
        "height": 2,
        "pixels": list(guest.DIB_EXPECTED_RGBA),
    }


def valid_file_info():
    return {
        "fileCount": 1,
        "nameMatches": True,
        "sizeMatches": True,
        "contentMatches": True,
        "rendered": True,
    }


def valid_focus_snapshot():
    return {
        "ownerHwnd": 0x110000,
        "ownerPid": 4200,
        "sequence": 77,
        "foregroundHwnd": 0x220000,
        "foregroundPid": 5300,
    }


def check_focus(**overrides):
    snap = valid_focus_snapshot()
    snap.update(overrides)
    return guest.check_focus_snapshot(
        snap,
        publisher_pid=4200,
        expected_seq=77,
        edge_pids={5300, 5400},
        guard_pid=6100,
    )


def complete_report():
    report = guest.new_report()
    report.update(
        ok=True,
        stage="pass",
        edgeVerified=True,
        networkDisabled=True,
        externalRequests=0,
        ownedPages=1,
        publisherProcessesCleaned=3,
    )
    for fmt in guest.FORMATS:
        report["formats"][fmt].update(
            ownerVerified=True,
            sequenceVerified=True,
            foregroundVerified=True,
            pasteVerified=True,
            exitZero=True,
            pasteEvents=1,
        )
    return report


class EnvironmentAndCliContract(unittest.TestCase):
    def setUp(self):
        self.env = {
            "GITHUB_ACTIONS": "true",
            "RUNNER_ENVIRONMENT": "github-hosted",
            "RUNNER_OS": "Windows",
            "RUNNER_TEMP": r"D:\a\_temp",
        }

    def test_valid_env_and_windows_absolute_temp(self):
        self.assertEqual(guest.validate_guest_env(self.env), self.env["RUNNER_TEMP"])
        for good in (r"C:\a\_temp", "D:/a/_temp", r"\\runner\share\temp"):
            self.assertTrue(guest.is_absolute_windows_path(good), good)

    def test_env_negative_cases_fail_closed_without_leaking_values(self):
        for key, bad in [
            ("GITHUB_ACTIONS", "false"),
            ("GITHUB_ACTIONS", ""),
            ("RUNNER_ENVIRONMENT", "self-hosted"),
            ("RUNNER_OS", "Linux"),
            ("RUNNER_OS", "windows"),
            ("RUNNER_TEMP", ""),
            ("RUNNER_TEMP", "relative\\temp"),
            ("RUNNER_TEMP", "D:relative"),
            ("RUNNER_TEMP", "/tmp/unix-style"),
            ("RUNNER_TEMP", "bad\x00path"),
        ]:
            with self.subTest(key=key, bad=bad):
                env = dict(self.env, **{key: bad})
                with self.assertRaises(ValueError) as ctx:
                    guest.validate_guest_env(env)
                if bad:
                    self.assertNotIn(bad, str(ctx.exception))
        for key in self.env:
            env = dict(self.env)
            del env[key]
            with self.assertRaises(ValueError):
                guest.validate_guest_env(env)
        for bad in ("C:\\plain", "C:/plain"):
            self.assertTrue(guest.is_absolute_windows_path(bad))
        for bad in ("", "temp", "\\rootless", "D:drive", 123, None):
            self.assertFalse(guest.is_absolute_windows_path(bad))

    def test_single_positional_exe_argument_only(self):
        self.assertEqual(guest.parse_exe_arg([r"C:\build\native.exe"]), r"C:\build\native.exe")
        for argv in (
            [],
            ["a.exe", "b.exe"],
            ["a.exe", "--guest-publish-html"],
            ["--guest-publish-html"],
            ["--flag"],
            ["native.dll"],
            ["native.exe\x00x"],
            [""],
            [123],
            "a.exe",
        ):
            with self.subTest(argv=argv):
                with self.assertRaises(ValueError):
                    guest.parse_exe_arg(argv)

    def test_publish_modes_are_exact_and_take_no_path(self):
        self.assertEqual(
            guest.PUBLISH_FLAGS,
            {
                "html": "--guest-publish-html",
                "image": "--guest-publish-image",
                "file": "--guest-publish-file",
            },
        )
        self.assertEqual(tuple(guest.FORMATS), ("html", "image", "file"))
        self.assertEqual(guest.EXPECTED_FILE_NAME, "Paste3000 sample 文件.txt")
        self.assertEqual(guest.EXPECTED_FILE_BYTES, b"Paste3000 disposable fixture")


class ReadyLineContract(unittest.TestCase):
    def test_valid_ready_lines_and_u32_bounds(self):
        self.assertEqual(guest.parse_ready_bytes(b"PUBLISH_READY 1\r\n"), 1)
        self.assertEqual(guest.parse_ready_bytes(b"PUBLISH_READY 4294967295\n"), 4294967295)

    def test_rejects_noncanonical_zero_out_of_range_and_extra_output(self):
        for raw in (
            b"",
            b"\n",
            b"PUBLISH_READY 0\r\n",
            b"PUBLISH_READY 0007\r\n",
            b"PUBLISH_READY -1\r\n",
            b"PUBLISH_READY +1\r\n",
            b"PUBLISH_READY  12\r\n",
            b"PUBLISH_READY 12 \r\n",
            b"PUBLISH_READY 12.0\r\n",
            b"PUBLISH_READY abc\r\n",
            b"PUBLISH_READY 4294967296\r\n",
            b"PUBLISH_READY 999999999999999999999999\r\n",
            b"PUBLISH_READY 12 extra\r\n",
            b"publish_ready 12\r\n",
            b" PUBLISH_READY 12\r\n",
            b"OTHER 1\nPUBLISH_READY 12\r\n",
            b"PUBLISH_READY 12\x00\r\n",
            b"PUBLISH_READY " + b"1" * 100 + b"\r\n",
            "PUBLISH_READY 12\r\n",
            b"\xff\xfe\r\n",
        ):
            with self.subTest(raw=raw):
                with self.assertRaises(ValueError):
                    guest.parse_ready_bytes(raw)


class Win32OwnershipAndForegroundContract(unittest.TestCase):
    def test_valid_owner_sequence_and_edge_foreground(self):
        self.assertEqual(
            check_focus(),
            {"owner": True, "sequence": True, "foreground": True},
        )

    def test_owner_must_belong_to_this_publisher_pid(self):
        self.assertFalse(check_focus(ownerHwnd=0)["owner"])
        self.assertFalse(check_focus(ownerHwnd=None)["owner"])
        self.assertFalse(check_focus(ownerPid=6100)["owner"])  # python guard process
        self.assertFalse(check_focus(ownerPid=5300)["owner"])  # Edge process
        self.assertFalse(check_focus(ownerPid=4201)["owner"])  # unrelated process
        self.assertFalse(check_focus(ownerPid=True)["owner"])
        self.assertFalse(check_focus(ownerPid="4200")["owner"])

    def test_sequence_must_match_nonzero_ready_sequence(self):
        self.assertFalse(check_focus(sequence=0)["sequence"])
        self.assertFalse(check_focus(sequence=76)["sequence"])
        self.assertFalse(check_focus(sequence=78)["sequence"])
        self.assertFalse(check_focus(sequence=True)["sequence"])
        self.assertFalse(check_focus(sequence="77")["sequence"])
        # Invalid expected sequence fails closed.
        snap = valid_focus_snapshot()
        out = guest.check_focus_snapshot(
            snap,
            publisher_pid=4200,
            expected_seq=0,
            edge_pids={5300},
            guard_pid=6100,
        )
        self.assertEqual(out, {"owner": False, "sequence": False, "foreground": False})

    def test_refuses_paste_unless_edge_foreground_and_owner_not_foreground(self):
        self.assertFalse(check_focus(foregroundPid=4200)["foreground"])  # publisher foreground
        self.assertFalse(check_focus(foregroundPid=9999)["foreground"])  # other app foreground
        self.assertFalse(check_focus(foregroundPid=6100)["foreground"])  # python foreground
        self.assertFalse(check_focus(foregroundHwnd=0)["foreground"])
        self.assertFalse(check_focus(foregroundHwnd=0x110000)["foreground"])  # owner HWND itself
        self.assertFalse(check_focus(foregroundPid=True)["foreground"])
        # Edge foreground flag never marks owner valid when owner belongs elsewhere.
        mixed = check_focus(ownerPid=9999)
        self.assertEqual(mixed, {"owner": False, "sequence": True, "foreground": True})
        # Publisher pid colliding with Edge pid or guard pid is rejected wholesale.
        for bad_kwargs in (
            {"publisher_pid": 5300},
            {"publisher_pid": 6100},
            {"edge_pids": set()},
            {"edge_pids": {True}},
        ):
            kwargs = dict(
                publisher_pid=4200,
                expected_seq=77,
                edge_pids={5300},
                guard_pid=6100,
            )
            kwargs.update(bad_kwargs)
            self.assertEqual(
                guest.check_focus_snapshot(valid_focus_snapshot(), **kwargs),
                {"owner": False, "sequence": False, "foreground": False},
            )


class HtmlDomContract(unittest.TestCase):
    def test_exact_fragment_with_bold_computed_style_passes(self):
        for tag in ("STRONG", "B", "SPAN"):
            for weight in ("700", "600", "800", "bold"):
                info = valid_html_info()
                info["elementTags"] = ["P", tag]
                info["fontWeight"] = weight
                self.assertTrue(guest.verify_html_dom(info), (tag, weight))

    def test_plain_text_or_wrong_node_structure_rejected(self):
        cases = []

        def add(**kw):
            info = valid_html_info()
            info.update(kw)
            cases.append(info)

        add(paragraphCount=0, elementTags=[], paragraphText="")
        add(paragraphCount=2)
        add(elementTags=["P"])  # plain <p> without bold inline node
        add(elementTags=["P", "EM"])
        add(elementTags=["DIV", "STRONG"])
        add(elementTags=["P", "STRONG", "SPAN"])
        add(elementTags=["P", 123])
        add(text="Paste3000 HTML 片段 &amp; marker")  # undecoded entity
        add(text=guest.EXPECTED_HTML_TEXT + "\n")
        add(text="Paste3000 HTML 片段  & marker")
        add(paragraphText="wrong")
        add(display="inline")
        add(marginTop="0px")
        add(marginBottom="0px")
        add(marginTop="1em")  # must be computed px
        add(marginTop="auto")
        add(fontSize="0px")
        add(fontWeight="400")  # normalized span without bold style must fail
        add(fontWeight="normal")
        add(fontWeight=True)
        add(paragraphCount=True)
        add(text=123)

        extra = valid_html_info()
        extra["innerHTML"] = guest.EXPECTED_HTML_TEXT
        cases.append(extra)
        missing = valid_html_info()
        del missing["fontWeight"]
        cases.append(missing)

        for info in cases:
            with self.subTest(info=info):
                self.assertFalse(guest.verify_html_dom(info))

    def test_bold_weight_and_css_px_helpers(self):
        self.assertTrue(guest.is_bold_weight("700"))
        self.assertTrue(guest.is_bold_weight("600"))
        self.assertTrue(guest.is_bold_weight("bold"))
        for bad in ("599", "500", "400", "normal", "", None, 700, True, "1001", "nan"):
            self.assertFalse(guest.is_bold_weight(bad), bad)
        self.assertEqual(guest.parse_css_px("16px"), 16.0)
        self.assertEqual(guest.parse_css_px("0.5px"), 0.5)
        for bad in ("16", "16px ", "-1px", "1em", "nanpx", "infpx", "", None, True):
            self.assertEqual(guest.parse_css_px(bad), None, bad)
        # parse_css_px intentionally parses 0px numerically; DOM check enforces > 0.
        self.assertEqual(guest.parse_css_px("0px"), 0.0)


class ImagePixelContract(unittest.TestCase):
    def test_expected_dib_orientation_and_bgr_to_rgba(self):
        # Top row of DIB (90,80,70 / 240,235,230 BGR) -> RGBA (70,80,90) / (230,235,240).
        self.assertEqual(
            list(guest.DIB_EXPECTED_RGBA),
            [70, 80, 90, 255, 230, 235, 240, 255, 10, 20, 30, 255, 40, 50, 60, 255],
        )
        self.assertTrue(guest.verify_image_result(valid_image_info()))

    def test_bottom_up_swap_bgr_swap_alpha_and_shape_rejected(self):
        cases = []
        swapped_rows = valid_image_info()
        p = swapped_rows["pixels"]
        swapped_rows["pixels"] = p[8:16] + p[0:8]
        cases.append(swapped_rows)

        bgr_order = valid_image_info()
        q = bgr_order["pixels"]
        bgr_order["pixels"] = [q[2], q[1], q[0], q[3]] * 4
        cases.append(bgr_order)

        for change in (
            {"width": 3},
            {"height": 1},
            {"imageCount": 0},
            {"imageCount": 2},
            {"imageCount": True},
            {"pixels": [255] * 16},
            {"pixels": [0] * 16},
            {"pixels": list(guest.DIB_EXPECTED_RGBA)[:12]},
        ):
            info = valid_image_info()
            info.update(change)
            cases.append(info)

        for bad_pixel in (-1, 256, True, 1.5, None):
            info = valid_image_info()
            info["pixels"][0] = bad_pixel
            cases.append(info)

        extra = valid_image_info()
        extra["dataUrl"] = "data:image/png;base64,secret"
        cases.append(extra)

        for info in cases:
            with self.subTest(info=info):
                self.assertFalse(guest.verify_image_result(info))


class FilePasteContract(unittest.TestCase):
    def test_real_clipboard_files_readback_contract(self):
        self.assertTrue(guest.verify_file_result(valid_file_info()))
        cases = []
        for change in (
            {"fileCount": 0},  # CF_HDROP not exposed as files: fail, never fake File
            {"fileCount": 2},
            {"fileCount": True},
            {"nameMatches": False},  # wrong filename
            {"sizeMatches": False},
            {"contentMatches": False},  # wrong content
            {"rendered": False},  # page did not render readback result
            {"nameMatches": 1},
            {"contentMatches": "true"},
            {"rendered": None},
        ):
            info = valid_file_info()
            info.update(change)
            cases.append(info)
        extra = valid_file_info()
        extra["path"] = "C:\\secret\\Paste3000 sample 文件.txt"
        cases.append(extra)
        missing = valid_file_info()
        del missing["contentMatches"]
        cases.append(missing)
        for info in cases:
            with self.subTest(info=info):
                self.assertFalse(guest.verify_file_result(info))


class ReportWhitelistContract(unittest.TestCase):
    def test_complete_report_passes_and_default_report_is_not_ok(self):
        default = guest.new_report()
        guest.validate_report(default)
        self.assertFalse(default["ok"])
        guest.validate_report(complete_report())

    def test_report_rejects_unknown_fields_raw_text_and_type_confusion(self):
        bad_reports = []
        for key, val in (
            ("stdout", "PUBLISH_READY 77"),
            ("stderr", "raw log"),
            ("error", "Traceback C:\\user path"),
            ("path", "D:\\runner\\temp"),
            ("sequence", 77),
            ("pid", 4200),
            ("clipboard", "foreign content"),
        ):
            r = complete_report()
            r[key] = val
            bad_reports.append(r)

        r = complete_report()
        r["stage"] = "failed at C:\\Users\\runner\\secret.txt"
        bad_reports.append(r)
        r = complete_report()
        r["stage"] = "pass"
        r["ok"] = False
        bad_reports.append(r)
        r = complete_report()
        r["stage"] = "html-owner"
        bad_reports.append(r)  # ok=True only allowed at stage pass
        r = complete_report()
        r["formats"]["html"]["pasteEvents"] = 2  # exactly one trusted paste on pass
        bad_reports.append(r)
        r = complete_report()
        r["formats"]["file"]["exitZero"] = False
        bad_reports.append(r)
        r = complete_report()
        r["externalRequests"] = 1
        bad_reports.append(r)
        r = complete_report()
        r["externalRequests"] = True
        bad_reports.append(r)
        r = complete_report()
        r["publisherProcessesCleaned"] = 4
        bad_reports.append(r)
        r = complete_report()
        r["ownedPages"] = -1
        bad_reports.append(r)
        r = complete_report()
        r["schemaVersion"] = True
        bad_reports.append(r)
        r = complete_report()
        r["edgeVerified"] = 1
        bad_reports.append(r)
        r = complete_report()
        r["formats"]["html"]["sequenceVerified"] = "true"
        bad_reports.append(r)
        r = complete_report()
        r["formats"]["extra"] = {}
        bad_reports.append(r)
        r = complete_report()
        r["formats"]["html"]["rawName"] = guest.EXPECTED_FILE_NAME
        bad_reports.append(r)

        for report in bad_reports:
            with self.subTest(report=report):
                with self.assertRaises(ValueError):
                    guest.validate_report(report)
                with self.assertRaises(ValueError):
                    guest.write_report_atomic(Path(tempfile.gettempdir()) / "never-written.json", report)

    def test_atomic_report_write_roundtrip_and_safe_failure_stage(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "browser.json"
            report = complete_report()
            guest.write_report_atomic(out, report)
            self.assertEqual(json.loads(out.read_text(encoding="utf-8")), report)
            self.assertEqual(sorted(p.name for p in Path(tmp).iterdir()), ["browser.json"])

            failed = guest.new_report()
            failed["stage"] = "file-focus"
            guest.write_report_atomic(out, failed)
            loaded = json.loads(out.read_text(encoding="utf-8"))
            self.assertFalse(loaded["ok"])
            self.assertEqual(loaded["stage"], "file-focus")

    def test_safe_exception_and_error_message_contain_no_input(self):
        err = guest.BrowserGuestError("file-owner")
        self.assertEqual(err.stage, "file-owner")
        self.assertIn("file-owner", str(err))
        self.assertNotIn("PUBLISH_READY", str(err))
        fallback = guest.BrowserGuestError("raw secret C:\\path")
        self.assertIn(fallback.stage, guest.SAFE_STAGES)
        self.assertNotIn("secret", str(fallback))

    def test_png_byte_validation(self):
        fake_png = (
            b"\x89PNG\r\n\x1a\n"
            + b"\x00\x00\x00\x0dIHDR" + b"\x00" * 17
            + b"\x00\x00\x00\x00IEND\xaeB\x60\x82"
        )
        self.assertTrue(guest.validate_png_bytes(fake_png))
        for bad in (
            b"",
            b"not a png" * 10,
            fake_png[:20],
            fake_png[:-4] + b"\x00\x00\x00\x00",
            b"\x89PNG\r\n\x1a\n" + b"\x00" * 100,
        ):
            self.assertFalse(guest.validate_png_bytes(bad), bad)


class SourceSafetyPolicy(unittest.TestCase):
    def test_guest_import_is_pure_and_no_forbidden_clipboard_or_fake_event_calls(self):
        self.assertNotIn("playwright", sys.modules)
        tree = ast.parse(GUEST_PATH.read_text(encoding="utf-8"))
        forbidden_attrs = {
            "OpenClipboard",
            "SetClipboardData",
            "GetClipboardData",
            "EmptyClipboard",
            "ImageGrab",
            "CopyFromScreen",
            "dispatchEvent",
            "execCommand",
        }
        for node in ast.walk(tree):
            if isinstance(node, ast.Attribute):
                self.assertNotIn(node.attr, forbidden_attrs, node.attr)
        text = GUEST_PATH.read_text(encoding="utf-8")
        for snippet in ("new ClipboardEvent", "new DataTransfer(", "dispatchEvent(", "execCommand("):
            self.assertNotIn(snippet, text)
        self.assertIn("set_content", text)
        self.assertIn("GetClipboardOwner", text)
        self.assertIn("GetWindowThreadProcessId", text)
        self.assertIn("GetClipboardSequenceNumber", text)
        self.assertIn("getComputedStyle", text)


if __name__ == "__main__":
    unittest.main()
