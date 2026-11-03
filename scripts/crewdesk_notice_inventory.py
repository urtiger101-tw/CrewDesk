#!/usr/bin/env python3
"""Inventory a locked metadata snapshot and a separately captured Cargo tree.

This script reads static evidence only. It never runs Cargo or copies runtime files.
Run into an empty output directory, with the metadata, lock and tree captured from
the same source state and feature selection. Missing upstream notices are reported,
not filled with a generic license or treated as cleared.
"""

import argparse
import hashlib
import json
import re
import tomllib
from pathlib import Path


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--metadata', type=Path, required=True)
    parser.add_argument('--lock', type=Path, required=True)
    parser.add_argument('--tree', type=Path, required=True)
    parser.add_argument('--source-root', type=Path, required=True)
    parser.add_argument('--runtime-dir', type=Path, required=True)
    parser.add_argument('--upstream-sources', type=Path, required=True,
                        help='JSON mapping name@version to pinned upstream files and URLs')
    parser.add_argument('--notices', type=Path, required=True)
    parser.add_argument('--report', type=Path, required=True)
    args = parser.parse_args()
    metadata = json.loads(args.metadata.read_text(encoding='utf-8-sig'))
    upstream = json.loads(args.upstream_sources.read_text(encoding='utf-8-sig'))
    lock = tomllib.loads(args.lock.read_text(encoding='utf-8-sig'))
    locked = {(p['name'], p['version'], p.get('source')): p for p in lock['package']}
    packages = metadata['packages']
    if set(locked) != {(p['name'], p['version'], p['source']) for p in packages}:
        raise SystemExit('metadata and lock package identities differ')
    wanted = set()
    for line in args.tree.read_text(encoding='utf-8-sig').splitlines():
        if not line.strip():
            continue
        match = re.match(r'^\s*([A-Za-z0-9_-]+) v([^\s]+)', line)
        if not match:
            raise SystemExit(f'unexpected cargo tree line: {line!r}')
        wanted.add((match.group(1), match.group(2)))
    known = {(p['name'], p['version']) for p in packages}
    if wanted - known:
        raise SystemExit(f'tree entries not in metadata: {sorted(wanted - known)}')
    if len(known) != len(packages):
        raise SystemExit('tree name/version is ambiguous between package sources')
    if not {('eframe', '0.33.3'), ('wgpu', '27.0.1'), ('rusqlite', '0.41.1'), ('vt100', '0.16.2')} <= wanted:
        raise SystemExit('tree does not contain the requested GUI/session/vt100 roots')
    args.notices.mkdir(parents=True, exist_ok=True)
    if any(args.notices.iterdir()):
        raise SystemExit('notices directory must be empty')
    emitted = {}

    def include(path):
        digest = sha(path)
        name = f'license-{digest}.txt'
        if digest not in emitted:
            (args.notices / name).write_bytes(path.read_bytes())
            emitted[digest] = name
        return {'source_path': str(path).replace('\\', '/'), 'sha256': digest, 'notice': name}

    records = []
    for p in sorted(packages, key=lambda p: (p['name'], p['version'], p['id'])):
        key = (p['name'], p['version'], p['source'])
        manifest = Path(p['manifest_path'])
        if p['source'] is None:
            relative = manifest.relative_to(Path(metadata['workspace_root']))
            manifest = args.source_root / relative
        selected = (p['name'], p['version']) in wanted
        files = []
        if selected:
            root = manifest.parent
            candidates = [x for x in root.iterdir() if x.is_file() and re.match(r'(?i)^(license|licence|copying|notice)([._-].*)?$', x.name)]
            if p.get('license_file'):
                candidates.append(root / p['license_file'])
            if p['name'] == 'epaint_default_fonts':
                candidates.extend((root / 'fonts' / n) for n in ['Hack-Regular.txt', 'OFL.txt', 'UFL.txt', 'emoji-icon-font-mit-license.txt'])
            files = [include(x) for x in sorted(set(candidates)) if x.is_file()]
            for item in upstream.get(f'{p["name"]}@{p["version"]}', []):
                source = args.upstream_sources.parent / item['file']
                if sha(source) != item['sha256']:
                    raise SystemExit(f'upstream evidence hash mismatch: {source}')
                found = include(source)
                found['source_path'] = item['url']
                found['provenance'] = item['provenance']
                files.append(found)
        records.append({'name': p['name'], 'version': p['version'], 'source': p['source'],
                        'checksum': locked[key].get('checksum'), 'license': p['license'],
                        'license_file': p['license_file'], 'manifest_path': str(manifest).replace('\\', '/'),
                        'manifest_sha256': sha(manifest), 'tree_member': selected, 'notice_files': files})
    runtime_manifest = args.runtime_dir / 'ConPTY-runtime.json'
    runtime_info = json.loads(runtime_manifest.read_text(encoding='utf-8-sig'))
    runtime_notice = include(args.runtime_dir / 'ConPTY-LICENSE.txt')
    runtime = []
    for entry in runtime_info['files']:
        actual = sha(args.runtime_dir / entry['name'])
        if actual.lower() != entry['sha256'].lower():
            raise SystemExit(f'runtime hash mismatch: {entry["name"]}')
        runtime.append({'name': entry['name'], 'sha256': actual, 'notices': [runtime_notice['notice']]})
    fonts_root = Path(next(p['manifest_path'] for p in packages if p['name'] == 'epaint_default_fonts')).parent / 'fonts'
    fonts = [{'name': n, 'source_path': str(fonts_root / n).replace('\\', '/'), 'sha256': sha(fonts_root / n)}
             for n in ['Hack-Regular.ttf', 'NotoEmoji-Regular.ttf', 'Ubuntu-Light.ttf', 'emoji-icon-font.ttf']]
    sqlite = Path(next(p['manifest_path'] for p in packages if p['name'] == 'libsqlite3-sys')).parent / 'sqlite3' / 'sqlite3.c'
    missing = [f'{p["name"]}@{p["version"]}' for p in records if p['tree_member'] and not p['notice_files'] and p['source'] is not None]
    report = {'status': 'STATIC_EVIDENCE_ONLY_REVIEW_REQUIRED',
              'scope': 'Complete metadata and lock set; tree_member marks the supplied Windows normal/build tree, not proof of linkage.',
              'metadata': {'path': str(args.metadata).replace('\\', '/'), 'sha256': sha(args.metadata)},
              'lock': {'path': str(args.lock).replace('\\', '/'), 'sha256': sha(args.lock)},
              'tree': {'path': str(args.tree).replace('\\', '/'), 'sha256': sha(args.tree)},
              'runtime_manifest': {'path': str(runtime_manifest).replace('\\', '/'), 'sha256': sha(runtime_manifest), 'data': runtime_info},
              'runtime_notice': runtime_notice, 'embedded_fonts': fonts,
              'bundled_sqlite_source': {'path': str(sqlite).replace('\\', '/'), 'sha256': sha(sqlite)},
              'packages': records}
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(report, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    lines = ['CrewDesk dependency notice index', '',
             'Static package tree evidence is not proof of final binary linkage or complete licensing.',
             'Entries without a local source notice require further upstream verification.',
             'The tree includes build dependencies; it is not a declaration that every entry is distributed.',
             '', 'Cargo tree entries (package, declared license, accompanying notice files):']
    for p in records:
        if p['tree_member']:
            names = ', '.join(x['notice'] for x in p['notice_files']) or 'NO LOCAL NOTICE FOUND'
            lines.append(f'{p["name"]} {p["version"]} | {p["license"]} | {names}')
    lines.extend(['', 'Embedded fonts: Hack-Regular, NotoEmoji-Regular, Ubuntu-Light and emoji-icon-font.',
                  'See the corresponding epaint_default_fonts license entries above.',
                  'System-installed Windows fallback fonts are not included.',
                  '', f'ConPTY/OpenConsole: {runtime_info["package"]} {runtime_info["version"]}',
                  f'Source: {runtime_info["source"]}', f'Package SHA-256: {runtime_info["package_sha256"]}',
                  f'License: {runtime_notice["notice"]}',
                  '', 'Bundled SQLite source: libsqlite3-sys sqlite3/sqlite3.c; inspect its public-domain',
                  'dedication and SQLite provenance separately. Source SHA-256: ' + sha(sqlite),
                  '', 'This index alone does not establish license compliance.'])
    index_path = args.notices / 'NOTICE-index.txt'
    index_path.write_text('\n'.join(lines) + '\n', encoding='utf-8')
    portable_upstream = {}
    for p in records:
        selected_upstream = [f for f in p['notice_files'] if f.get('provenance')]
        if selected_upstream:
            portable_upstream[f'{p["name"]}@{p["version"]}'] = [
                {'file': f['notice'], 'sha256': f['sha256'], 'url': f['source_path'],
                 'provenance': f['provenance']} for f in selected_upstream]
    upstream_path = args.notices / 'UPSTREAM-SOURCES.txt'
    upstream_path.write_text(json.dumps(portable_upstream, indent=2) + '\n', encoding='utf-8')
    notice_entries = [{'name': emitted[h], 'sha256': h} for h in sorted(emitted)]
    notice_entries.append({'name': index_path.name, 'sha256': sha(index_path)})
    notice_entries.append({'name': upstream_path.name, 'sha256': sha(upstream_path)})
    inventory = {'schema': 1, 'notices': notice_entries,
                 'runtime': runtime, 'dependencies': []}
    (args.notices / 'inventory.json').write_text(json.dumps(inventory, indent=2) + '\n', encoding='utf-8')
    print(json.dumps({'all_packages': len(records), 'tree_packages': sum(p['tree_member'] for p in records),
                      'notice_files': len(notice_entries), 'tree_packages_without_source_notice': missing}, indent=2))


if __name__ == '__main__':
    main()
