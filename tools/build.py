#!/usr/bin/env python3
"""Create OpenWrt v3 apk and/or opkg packages. No network access during build."""
import argparse
import gzip
import hashlib
import io
import os
import re
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

BASE = Path(__file__).resolve().parents[1]
PACKAGE = 'luci-app-phoneproxy'
MAKEFILE = (BASE / 'Makefile').read_text()
UPSTREAM = re.search(r'^PKG_VERSION:=(.+)$', MAKEFILE, re.M)[1].strip()
REVISION = re.search(r'^PKG_RELEASE:=(\d+)$', MAKEFILE, re.M)[1]
VERSION = f'{UPSTREAM}-r{REVISION}'
CORE_VERSION = '1.19.36'
GEO_REVISION = re.search(r'^GEO_REVISION:=([a-f0-9]{40})$', MAKEFILE, re.M)[1]
GEO_FILES = {
    'country.mmdb': ('Country.mmdb', re.search(r'^GEOIP_HASH:=([a-f0-9]{64})$', MAKEFILE, re.M)[1]),
    'geosite.dat': ('GeoSite.dat', re.search(r'^GEOSITE_HASH:=([a-f0-9]{64})$', MAKEFILE, re.M)[1]),
}
DEPENDS = 'luci-base firewall4 rpcd'
NATIVE = 'aarch64-unknown-linux-musl'
WASM = 'wasm32-unknown-unknown'
BINARIES = {
    'usr/libexec/rpcd/phoneproxy': BASE / 'target' / NATIVE / 'release/phoneproxy',
    'www/luci-static/resources/phoneproxy/importer.wasm': BASE / 'target' / WASM / 'release/phoneproxy_import.wasm',
}


def compile_rust():
    for package, target in [('phoneproxy', NATIVE), ('phoneproxy-import', WASM)]:
        subprocess.run(['cargo', 'build', '--release', '--locked', '--target-dir', BASE / 'target',
                        '--target', target, '-p', package], cwd=BASE, check=True)
    native, wasm = [p.read_bytes()[:20] for p in BINARIES.values()]
    if not native.startswith(b'\x7fELF\x02\x01') or native[18:20] != b'\xb7\x00' or not wasm.startswith(b'\0asm'):
        raise RuntimeError('Expected a Linux AArch64 ELF and the WebAssembly importer')



CORE_HASH = '8ded8c0519e8c10cecdc0e41f1317e798c47947f7337c91a562600ab3ce60925'
EPOCH = int(os.environ.get('SOURCE_DATE_EPOCH', '1798243200'))


def archive(entries):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode='w', format=tarfile.GNU_FORMAT) as out:
        for path, content, mode in entries:
            info = tarfile.TarInfo('./' + path)
            info.mtime = EPOCH
            info.mode = mode
            info.uid = info.gid = 0
            if content is None:
                info.type = tarfile.DIRTYPE
                out.addfile(info)
            else:
                info.size = len(content)
                out.addfile(info, io.BytesIO(content))
    return gzip.compress(buf.getvalue(), compresslevel=6, mtime=0)


def ipk(stage, dest, description, full):
    paths = sorted(stage.rglob('*'))
    data = archive((str(p.relative_to(stage)), p.read_bytes() if p.is_file() else None, p.stat().st_mode & 0o777) for p in paths)
    control = f'''Package: {PACKAGE}
Version: {VERSION}
Depends: {", ".join(DEPENDS.split())}
Section: luci
Architecture: all
Maintainer: PhoneProxy
License: GPL-3.0-only
Installed-Size: {sum(p.stat().st_size for p in paths if p.is_file())}
Description: {description}
'''
    scripts = [(s, (BASE/'packaging'/s).read_bytes(), 0o755) for s in ('prerm','postinst','postrm')]
    scripts.append(('preinst', (BASE/'packaging/preinst-arm64').read_bytes(), 0o755))
    meta = archive([('control',control.encode(),0o644), *scripts])
    package = archive([('debian-binary',b'2.0\n',0o644), ('data.tar.gz',data,0o644),
                       ('control.tar.gz',meta,0o644)])
    (dest / f'{PACKAGE}_{VERSION}_all.ipk').write_bytes(package)


def apk(stage, dest, description, full, command):
    listing = stage/'lib/apk/packages'/f'{PACKAGE}.list'
    listing.parent.mkdir(parents=True, exist_ok=True)
    listing.write_text(''.join('/' + str(p.relative_to(stage)) + '\n'
                               for p in sorted(stage.rglob('*')) if p.is_file()))
    for p in list(stage.rglob('*')) + [stage]:
        os.utime(p,(EPOCH,EPOCH))
    scripts = stage.parent/'scripts'
    shutil.copytree(BASE/'packaging',scripts)
    pre = (scripts/'preinst-arm64').read_text()
    (scripts/'pre-upgrade').write_text(pre.removesuffix('exit 0\n')
                                      + (scripts/'prerm').read_text())
    opts = [
        command, 'mkpkg',
        '--info', f'name:{PACKAGE}', '--info', f'version:{VERSION}',
        '--info', f'description:{description}', '--info', 'arch:noarch',
        '--info', 'license:GPL-3.0-only', '--info', f'origin:{PACKAGE}',
        '--info', 'maintainer:PhoneProxy', '--info', 'depends:' + DEPENDS,
        '--script', 'post-install:scripts/postinst', '--script', 'post-upgrade:scripts/postinst',
        '--script', 'pre-deinstall:scripts/prerm', '--script', 'post-deinstall:scripts/postrm',
        '--script', 'pre-upgrade:scripts/pre-upgrade',
        '--files', 'files', '--output', 'package.apk'
    ]
    opts.extend(['--script','pre-install:scripts/preinst-arm64'])
    if callable(command):
        command(stage.parent, opts[1:])
    else:
        subprocess.run(opts,check=True,cwd=stage.parent)
    shutil.copyfile(stage.parent/'package.apk', dest/f'{PACKAGE}-{VERSION}.apk')


def download_name(relative):
    variant, name = Path(relative).parts
    return name.replace(PACKAGE, f'{PACKAGE}-{variant}', 1)


def build(opts, full):
    variant = 'arm64' if full else 'lite'
    dest = opts.output / variant
    dest.mkdir(exist_ok=True, parents=True)
    desc = 'LuCI per-device proxy (Rust, ARM64), ' + (f'ARM64 with Mihomo v{CORE_VERSION}' if full else 'requires a local Mihomo binary')
    with tempfile.TemporaryDirectory() as tmp:
        stage = Path(tmp) / 'files'
        shutil.copytree(BASE/'root',stage,symlinks=True,ignore=shutil.ignore_patterns('.DS_Store','._*'))
        for relative, source in BINARIES.items():
            dest_file = stage / relative
            dest_file.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, dest_file)
        (stage/'usr/share/phoneproxy').mkdir(exist_ok=True, parents=True)
        shutil.copyfile(BASE/'LICENSE',stage/'usr/share/phoneproxy/LICENSE')
        shutil.copyfile(BASE/'packaging/GEO-NOTICE',stage/'usr/share/phoneproxy/GEO-NOTICE')
        for filename, (name, digest) in GEO_FILES.items():
            source = opts.cache / filename
            if not source.is_file() or hashlib.sha256(source.read_bytes()).hexdigest() != digest:
                raise SystemExit(f'Missing or invalid {filename}. Run tools/ci.py to verify the database cache.')
            shutil.copyfile(source, stage/'usr/share/phoneproxy'/name)
        for f in stage.rglob('*'):
            if f.is_symlink():
                raise ValueError(f'Unexpected package symlink: {f}')
            executable = str(f.relative_to(stage)) in {
                'etc/init.d/phoneproxy', 'usr/libexec/rpcd/phoneproxy'
            }
            f.chmod(0o755 if executable or f.is_dir() else 0o644)
        if full:
            if hashlib.sha256(opts.core.read_bytes()).hexdigest() != CORE_HASH:
                raise SystemExit('Mihomo archive SHA-256 mismatch')
            (stage/'usr/lib/phoneproxy').mkdir(parents=True)
            shutil.copyfile(opts.core,stage/'usr/lib/phoneproxy/mihomo.gz')
            shutil.copyfile(BASE/'packaging/NOTICE',stage/'usr/share/phoneproxy/NOTICE')
        if opts.format in ('ipk','both'):
            ipk(stage,dest,desc,full)
        if opts.format in ('apk','both'):
            apk(stage,dest,desc,full,opts.apk)
    for file in sorted(dest.glob(f'*{VERSION}*')):
        if file.suffix in ['.apk','.ipk']:
            print(variant, file.name, file.stat().st_size, flush=True)


def checksum(output, full=True, fmt='both'):
    entries = {}
    for variant in (('arm64', 'lite') if full else ('lite',)):
        for kind, filename in [('apk', f'{PACKAGE}-{VERSION}.apk'), ('ipk', f'{PACKAGE}_{VERSION}_all.ipk')]:
            if fmt not in ('both', kind):
                continue
            rel = f'{variant}/{filename}'
            entries[rel] = hashlib.sha256((output/rel).read_bytes()).hexdigest()
    (output/'SHA256SUMS').write_text(''.join(f'{v}  {k}\n' for k,v in entries.items()))
    return entries


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cache',type=Path,default=BASE/'.work/cache',help='Directory of verified GeoIP and GeoSite data')
    parser.add_argument('--core',type=Path,help='Also build ARM64 packages with the exact upstream release .gz')
    parser.add_argument('--format',choices=['ipk','apk','both'],default='both')
    parser.add_argument('--output',type=Path,default=BASE/'dist')
    parser.add_argument('--apk',default='apk',help='Path to apk-tools v3 with the mkpkg applet')
    opts = parser.parse_args()
    compile_rust()
    build(opts,False)
    if opts.core:
        build(opts,True)
    checksum(opts.output, bool(opts.core), opts.format)
