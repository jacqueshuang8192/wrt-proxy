#!/usr/bin/env python3
"""Make an offline Mac distribution with packages, source, tests and the guides."""
from pathlib import Path
import hashlib
import re
import shutil
import zipfile
from build import UPSTREAM, download_name

root = Path(__file__).resolve().parents[1]
dest = root / 'dist'
basename = 'PhoneProxy-ZWRT-' + UPSTREAM
zipfile_path = dest / (basename + '.zip')
allowed = ('root', 'crates', 'tools', 'tests', 'packaging', 'docs', '.github/workflows')
paths = [root / p for p in ('.gitignore','README.md','安装手机代理.command','LICENSE','Makefile',
                             'Cargo.toml','Cargo.lock','.cargo/config.toml','dist/SHA256SUMS')]
for sub in allowed:
    paths.extend(p for p in sorted((root / sub).rglob('*')) if p.is_file() and
                 not any(s.startswith('.') or s=='__pycache__' for s in p.relative_to(root / sub).parts))
for file in paths:
    if file.suffix == '.md':
        for link in re.findall(r'\]\(([^)]+)\)', file.read_text()):
            if not link.startswith('https://') and (file.parent/link).resolve() not in paths:
                raise ValueError(f'Broken link: {file.name} -> {link}')
# A compact source-only ZIP keeps .github/workflows at repository root.
source_path = dest / ('PhoneProxy-GitHub-' + UPSTREAM + '.zip')
with zipfile.ZipFile(source_path,'w',zipfile.ZIP_DEFLATED,compresslevel=7) as z:
    for f in paths:
        if dest in f.parents:
            continue
        if f.is_symlink() or not f.is_file():
            raise ValueError(f'Invalid source path: {f}')
        z.write(f,f.relative_to(root).as_posix())
with zipfile.ZipFile(source_path,'r') as z:
    assert '.github/workflows/openwrt.yml' in z.namelist()
    assert not z.testzip()

hashes = {}
for line in (dest/'SHA256SUMS').read_text().splitlines():
    digest, rel = line.split('  ', 1)
    assert hashlib.sha256((dest / rel).read_bytes()).hexdigest() == digest
    hashes[rel] = digest
    paths.append(dest / rel)
assert len(hashes) == 4
with zipfile.ZipFile(zipfile_path, 'w', zipfile.ZIP_DEFLATED, compresslevel=7) as z:
    for f in paths:
        assert f.is_file() and not f.is_symlink()
        arc = basename + '/' + f.relative_to(root).as_posix()
        mode = zipfile.ZIP_STORED if f.suffix in ['.apk','.ipk','.png'] else zipfile.ZIP_DEFLATED
        z.write(f,arc,compress_type=mode)
with zipfile.ZipFile(zipfile_path,'r') as z:
    assert not z.testzip()
    assert z.getinfo(basename + '/安装手机代理.command').external_attr >> 16 & 0o111
    for rel,digest in hashes.items():
        assert hashlib.sha256(z.read(basename + '/dist/' + rel)).hexdigest() == digest
    assert all('/.work/' not in f and '/node_modules/' not in f for f in z.namelist())
digest = hashlib.sha256(zipfile_path.read_bytes()).hexdigest()
zipfile_path.with_suffix('.zip.sha256').write_text(f'{digest}  {zipfile_path.name}\n')
print(f'{len(paths)} files, {zipfile_path.stat().st_size} bytes, SHA256 {digest}')

# Actions' unarchived upload takes its name from the file. Keep the native
# package names in the Mac bundle and give each direct download a unique name.
downloads = dest/'downloads'
downloads.mkdir(exist_ok=True)
files = []
for rel, pkg_hash in hashes.items():
    out = downloads/download_name(rel)
    source = dest/rel
    files.append((source, out, pkg_hash))
files.append((zipfile_path,downloads/zipfile_path.name,digest))
for src, target, expected in files:
    if target.exists():
        target.unlink()
    try:
        target.hardlink_to(src)
    except OSError:
        shutil.copyfile(src,target)
    if hashlib.sha256(target.read_bytes()).hexdigest() != expected:
        raise ValueError(f'Unexpected digest: {target}')
(downloads/'SHA256SUMS').write_text(''.join(f'{h}  {target.name}\n' for _,target,h in files))
