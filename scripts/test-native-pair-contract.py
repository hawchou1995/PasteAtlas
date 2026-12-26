"""Pure paired result validation. No process launch or Win32 import."""
import json
import unittest
import native_pair as pair


class Contract(unittest.TestCase):
    def sample(self, index=0):
        return {'round':index, 'readyMs':2,'firstFrameMs':3,'ftsMs':[0.5]*10}

    def test_rejects_changed_schema_and_incoherent_timing(self):
        for value in (True, -1, float('inf'), float('nan'), '3', None):
            for key in ('readyMs','firstFrameMs','ftsMs'):
                row=self.sample()
                row[key]=value if key!='ftsMs' else [value]+row[key][1:]
                with self.assertRaises(ValueError):
                    pair.parse_sample('PAIR_SAMPLE '+json.dumps(row),0)
        for change in ({'round':1},{'round':False},{'ftsMs':[1]*9},{'extra':'raw'}, {'readyMs':4}):
            with self.assertRaises(ValueError):
                pair.parse_sample('PAIR_SAMPLE '+json.dumps(self.sample()|change),0)
        self.assertEqual(pair.parse_sample('PAIR_SAMPLE '+json.dumps(self.sample()),0),self.sample())

    def test_failure_diagnostics_accept_only_fixed_stages(self):
        raw = b'PAIR_STAGE app\r\nPAIR_STAGE window\r\nC:/private/data\n'
        self.assertEqual(pair.last_stage(raw), 'window')
        self.assertEqual(pair.last_stage(b'PAIR_STAGE app\nPAIR_STAGE ready\n'), 'ready')
        for data in (b'', b'PAIR_STAGE window data', b'PAIR_STAGE C:/private',
                     b'PAIR_STAGE not-allowed', b'Error: unknown', b'garbage PAIR_STAGE app'):
            self.assertEqual(pair.last_stage(data), 'unknown')
        for raw, reason in ((b'', 'early-exit'), (b'untrusted path', 'unexpected-output'),
                            (b'PAIR_SAMPLE {}', 'invalid-sample')):
            with self.assertRaises(pair.PairFailure) as caught:
                pair.read_sample(raw, 0)
            self.assertEqual(str(caught.exception), reason)
        valid = 'PAIR_SAMPLE ' + json.dumps(self.sample())
        self.assertEqual(pair.read_sample((valid + '\r\n').encode(), 0), valid)

    def test_process_and_duration_gates(self):
        points=[dict(seconds=5*i, privateBytes=9000000, workingBytes=5000000,
                     cpuSeconds=i/10, processes=2, webviews=0) for i in range(61)]
        pair.validate_series(points,'slint')
        for series in (points[:-1],points[:1]+points[12:],points[::-1],points[:25]+[dict(points[25],webviews=1)]+points[26:]):
            with self.assertRaises(ValueError):
                pair.validate_series(series,'slint')
        with self.assertRaises(ValueError):
            pair.validate_series(points,'tauri')
        pair.validate_series([dict(row,webviews=1) for row in points],'tauri')

    def test_five_minutes_means_elapsed_since_the_first_snapshot(self):
        points = [dict(seconds=5*i, privateBytes=1, workingBytes=1, processes=2,
                       webviews=1, cpuSeconds=0) for i in range(61)]
        points[0]['seconds'] = 0.125
        with self.assertRaisesRegex(pair.PairFailure, '^series-span$'):
            pair.validate_series(points, 'tauri')
        points[-1]['seconds'] = 300.125
        pair.validate_series(points, 'tauri')
        for key, val, why in [('privateBytes',0,'memory'), ('workingBytes',0,'memory'),
                              ('webviews',0,'browser'), ('webviews',2,'processes'),
                              ('seconds',4,'interval'), ('cpuSeconds',-1,'cpu')]:
            bad = points.copy()
            bad[2] = dict(bad[2], **{key:val})
            with self.assertRaisesRegex(pair.PairFailure, '^series-2-'+why+'$'):
                pair.validate_series(bad, 'tauri')

    def test_sampling_deadlines_include_the_initial_collection_cost(self):
        from unittest.mock import patch
        from types import SimpleNamespace
        import contextlib
        clock = [80.0]
        process = SimpleNamespace(pid=7, create_time=lambda:1, name=lambda:'fixture.exe',
                                  children=lambda recursive:[], is_running=lambda:True,
                                  oneshot=contextlib.nullcontext,
                                  cpu_times=lambda:SimpleNamespace(user=0, system=1))
        def snapshot():
            clock[0] += 0.125 if clock[0] == 80.0 else 0.001
            return SimpleNamespace(private=7, rss=5)
        process.memory_info = snapshot
        fake = SimpleNamespace(perf_counter=lambda:clock[0], monotonic=lambda:clock[0],
                               sleep=lambda delay:clock.__setitem__(0,clock[0]+delay))
        with patch.dict('sys.modules', psutil=SimpleNamespace(Process=lambda pid:process)), \
                patch.object(pair,'time',fake):
            series = pair.measure(7,'slint')
        self.assertEqual(len(series),61)
        self.assertGreaterEqual(series[-1]['seconds']-series[0]['seconds'],300)

    def test_one_new_process_then_two_window_reopens_per_cycle(self):
        lines=['PAIR_SAMPLE '+json.dumps(self.sample(i)) for i in range(3)]+['PAIR_PASS']
        samples=pair.validate_run(lines,b'a',b'a',process_index=4)
        self.assertEqual([(s['processIndex'],s['sampleKind']) for s in samples],
                         [(4,'new-process'),(4,'window-reopen'),(4,'window-reopen')])
        for bad in (0, 6, True, '1'):
            with self.assertRaises(ValueError):
                pair.validate_run(lines,b'a',b'a',process_index=bad)

    def test_file_identity_and_sequence(self):
        pair.validate_run(['PAIR_SAMPLE '+json.dumps(self.sample(i)) for i in range(3)]+['PAIR_PASS'],b'a',b'a',1)
        for suffix in ([],['PAIR_PASS','PAIR_PASS'],['other']):
            with self.assertRaises(ValueError):
                pair.validate_run(['PAIR_SAMPLE '+json.dumps(self.sample(i)) for i in range(3)]+suffix,b'a',b'a',1)
        with self.assertRaises(ValueError):
            pair.validate_run(['PAIR_SAMPLE '+json.dumps(self.sample(i)) for i in range(3)]+['PAIR_PASS'],b'a',b'b',1)

if __name__=='__main__':
    unittest.main()
