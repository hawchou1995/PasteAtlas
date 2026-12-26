"""Run sequential, read-only Slint and Tauri fixture windows on one Windows VM."""
import hashlib
import json
import math
import os
from pathlib import Path
import queue
import random
import re
import shutil
import subprocess
import sys
import threading
import time


def require(condition):
    if not condition:
        raise ValueError('paired guest contract violation')


def duration(value):
    return type(value) in (int, float) and math.isfinite(value) and 0 <= value <= 120_000


def parse_sample(line, index):
    require(line.startswith('PAIR_SAMPLE '))
    item = json.loads(line[12:])
    require(isinstance(item, dict) and set(item) == {'round', 'readyMs', 'firstFrameMs', 'ftsMs'})
    require(type(item['round']) is int and item['round'] == index)
    require(duration(item['readyMs']) and duration(item['firstFrameMs']))
    require(item['readyMs'] <= item['firstFrameMs'])
    fts = item['ftsMs']
    require(isinstance(fts, list) and len(fts) == 10 and all(map(duration, fts)))
    return item


class PairFailure(ValueError):
    """A fixed diagnostic, never a path, raw exception, or guest output."""


def last_stage(data):
    pattern = rb'PAIR_STAGE (guard|app|ready|profile|database|query|window|draw|fts|destroy|close|exit)'
    for line in reversed(data.splitlines()):
        match = re.fullmatch(pattern, line)
        if match:
            return match[1].decode('ascii')
    return 'unknown'


def read_sample(data, index):
    if not data:
        raise PairFailure('early-exit')
    if not data.startswith(b'PAIR_SAMPLE '):
        raise PairFailure('unexpected-output')
    try:
        line = data.decode('ascii').strip()
        parse_sample(line, index)
        return line
    except ValueError:
        raise PairFailure('invalid-sample') from None


def validate_run(lines, before, after, process_index):
    require(type(process_index) is int and 1 <= process_index <= 5)
    require(len(lines) == 4 and lines[3] == 'PAIR_PASS' and before == after)
    return [dict(parse_sample(line, i), processIndex=process_index,
                 sampleKind='new-process' if i == 0 else 'window-reopen')
            for i, line in enumerate(lines[:3])]


def validate_point(item, host, index, previous):
    if not (item['privateBytes'] > 0 and item['workingBytes'] > 0):
        raise PairFailure(f'series-{index}-memory')
    if not 0 <= item['webviews'] < item['processes']:
        raise PairFailure(f'series-{index}-processes')
    if (item['webviews'] > 0) != (host == 'tauri'):
        raise PairFailure(f'series-{index}-browser')
    if previous is not None:
        if not 0 < item['seconds'] - previous['seconds'] < 15:
            raise PairFailure(f'series-{index}-interval')
        if not item['cpuSeconds'] >= previous['cpuSeconds']:
            raise PairFailure(f'series-{index}-cpu')


def validate_series(series, host):
    if len(series) != 61 or not 0 <= series[0]['seconds'] < 3:
        raise PairFailure('series-start')
    if not series[-1]['seconds'] - series[0]['seconds'] >= 300:
        raise PairFailure('series-span')
    for index, item in enumerate(series):
        validate_point(item, host, index, series[index-1] if index else None)


def measure(pid, host):
    import psutil
    root = psutil.Process(pid)
    # On this Windows Python 3.12 guest use QPC, and anchor the five minutes
    # to the first completed snapshot, including time spent walking the tree.
    start = time.perf_counter()
    series, totals = [], {}
    for i in range(61):
        if i:
            deadline = start + series[0]['seconds'] + 5*i
            time.sleep(max(0, deadline - time.perf_counter()))
        private = working = count = webviews = 0
        require(root.is_running())
        for process in [root, *root.children(recursive=True)]:
            try:
                with process.oneshot():
                    name = process.name().lower()
                    memory = process.memory_info()
                    cpu = process.cpu_times()
                    identity = (process.pid, process.create_time())
            except psutil.NoSuchProcess:
                if process == root:
                    raise
                continue
            totals[identity] = max(totals.get(identity, 0), cpu.user + cpu.system)
            private += memory.private
            working += memory.rss
            count += 1
            webviews += int(name in ('msedgewebview2.exe', 'webviewhost.exe', 'msedge.exe', 'chrome.exe'))
        point = dict(seconds=time.perf_counter()-start, privateBytes=private, workingBytes=working,
                     processes=count, webviews=webviews, cpuSeconds=sum(totals.values()))
        validate_point(point, host, i, series[-1] if series else None)
        series.append(point)
    validate_series(series, host)
    return series


def run_one(exe, directory, host, process_index, expected):
    soak = process_index == 5
    import psutil
    db = directory/'synthetic.sqlite3'
    require(hashlib.sha256(db.read_bytes()).digest() == expected)
    mode = '--guest-pair-soak' if soak else '--guest-pair'
    lines, series = [], []
    process = subprocess.Popen([exe, mode], cwd=directory, stdin=subprocess.DEVNULL,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               creationflags=subprocess.CREATE_NO_WINDOW)
    messages = queue.Queue(6)

    def receive():
        for _ in range(5):
            data = process.stdout.readline(4096)
            messages.put(data)
            if not data:
                break

    stage = 'unknown'

    def diagnostics():
        nonlocal stage
        for line in iter(lambda: process.stderr.readline(4096), b''):
            marker = last_stage(line)
            if marker != 'unknown':
                stage = marker

    thread = threading.Thread(target=receive, daemon=True)
    trace = threading.Thread(target=diagnostics, daemon=True)
    trace.start()
    thread.start()
    try:
        for index in range(3):
            lines.append(read_sample(messages.get(timeout=90), index))
        if soak:
            series = measure(process.pid, host)
        lines.append(messages.get(timeout=65).decode('ascii').strip())
        require(messages.get(timeout=20) == b'' and process.wait(timeout=20) == 0)
        samples = validate_run(lines, expected, hashlib.sha256(db.read_bytes()).digest(), process_index)
        return samples, series
    except Exception as error:
        trace.join(1)
        reason = str(error) if isinstance(error, PairFailure) else type(error).__name__
        raise PairFailure(f'{stage}-{len(lines)}-{reason}') from None
    finally:
        if process.poll() is None:
            try:
                for child in psutil.Process(process.pid).children(recursive=True):
                    try:
                        child.kill()
                    except psutil.NoSuchProcess:
                        continue
            finally:
                process.kill()
                process.wait(10)
        thread.join(3)
        trace.join(3)
        process.stdout.close()
        process.stderr.close()


def main():
    require(sys.platform == 'win32' and os.environ.get('GITHUB_ACTIONS') == 'true'
            and os.environ.get('RUNNER_ENVIRONMENT') == 'github-hosted'
            and os.environ.get('RUNNER_OS') == 'Windows' and len(sys.argv) == 3)
    root = Path(os.environ['RUNNER_TEMP'])
    require(root.is_absolute() and root.is_dir())
    root = root.resolve(strict=True)
    files = {host: Path(exe).resolve(strict=True) for host, exe in zip(('slint', 'tauri'), sys.argv[1:])}
    require(files['slint'].name == 'paste3000-native-readonly.exe' and files['tauri'].name == 'guest_pair.exe')
    data = {host: dict(samples=[], series=[], executableBytes=exe.stat().st_size) for host, exe in files.items()}
    result = dict(hosts=data, order=[], unchanged=False, sha=os.environ['GITHUB_SHA'])
    out = root/'paste3000-paired-report'
    out.mkdir(exist_ok=True)
    seed = subprocess.run([files['slint'], '--guest-pair-seed'], capture_output=True, timeout=90, check=True)
    match = re.fullmatch(rb'PAIR_FIXTURE (paste3000-m2-[A-Za-z0-9]{6})\r?\n', seed.stdout)
    require(match)
    directory = root/match[1].decode('ascii')
    require(directory.resolve(strict=True) == directory and directory.parent == root)
    db = directory/'synthetic.sqlite3'
    require(db.resolve(strict=True) == db and db.is_file())
    before = hashlib.sha256(db.read_bytes()).digest()
    stage = 'seed'
    try:
        for cycle in range(5):
            order = list(files)
            random.SystemRandom().shuffle(order)
            result['order'].append(order)
            for host in order:
                stage = f'{host}-{cycle}'
                print('Starting paired fixture', stage, flush=True)
                samples, series = run_one(files[host], directory, host, cycle + 1, before)
                data[host]['samples'].extend(samples)
                if series:
                    data[host]['series'] = series
        require(all(len(item['samples']) == 15 and item['series'] for item in data.values()))
        result['unchanged'] = True
        (out/'pair.json').write_text(json.dumps(result, allow_nan=False), encoding='utf-8')
    except Exception as error:
        reason = str(error) if isinstance(error, PairFailure) else type(error).__name__
        (out/'failure.json').write_text(json.dumps({'stage': stage, 'error': reason}), encoding='utf-8')
        raise RuntimeError(f'Paired guest failed at {stage} ({reason})') from None
    finally:
        shutil.rmtree(directory)
    print('PASS identical database, 5 new processes and 10 in-process window reopens, 150 FTS and 5 minutes per host')


if __name__ == '__main__':
    main()
