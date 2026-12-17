"""Collect offline notices from the locked Windows Cargo graphs and toolchain.
Package project URLs only. In particular Cargo's source paths and cache
directories must not enter the end-user files.
"""
from pathlib import Path
from collections import defaultdict
from typing import Iterator
from urllib.parse import urlsplit
import argparse, hashlib, json, re, shutil, subprocess, tomllib
ROOT=Path(__file__).resolve().parents[2]
NATIVE=ROOT/'native'
LICENSES=NATIVE/'licenses'
TRIPLE='x86_64-pc-windows-msvc'
MANIFESTS=['','intelligence','installer/guard','data','engine']
GPL='mihomo-v1.19.24-GPL-3.0.txt'
TAFFY='taffy-0.16.1-MIT.txt'
APACHE='GPUI-Apache-2.0.txt'

def sha(b):return hashlib.sha256(b).hexdigest()
def command(*args):
    return subprocess.check_output(args,cwd=ROOT,encoding='utf8',errors='strict')
def trusted(uri):
    try:
        parsed=urlsplit(uri)
        return (parsed.scheme=='https' and parsed.hostname and not parsed.username
                and not parsed.password and not parsed.query and not parsed.fragment)
    except ValueError:return False
def patched_sha(root):
    rows=[]
    for f in sorted(root.rglob('*')):
        if not f.is_file():continue
        if f.is_symlink() or not f.resolve().is_relative_to(root.resolve()):
            raise ValueError('Unexpected link in UIA dependency')
        rows.append(sha(f.read_bytes().replace(b'\r\n',b'\n'))+'  '+f.relative_to(root).as_posix()+'\n')
    return sha(''.join(rows).encode())
def graphs():
    all_packages={}
    graphs=defaultdict(set)
    for rel in MANIFESTS:
        base=NATIVE/rel
        doc=tomllib.loads((base/'Cargo.lock').read_text('utf8'))
        locked={(p['name'],p['version']):p['checksum'] for p in doc['package'] if p.get('source')}
        metadata=json.loads(command('cargo.exe','metadata','--format-version','1','--locked','--offline',
            '--manifest-path',str(base/'Cargo.toml'),'--filter-platform',TRIPLE))
        for p in metadata['packages']:
            if p.get('source') is None:
                if not Path(p['manifest_path']).resolve().is_relative_to(NATIVE):
                    raise ValueError('Non-project path dependency')
                if p['name']=='accesskit_windows':
                    home=NATIVE/'vendor/accesskit_windows'
                    if (p['version']!='0.34.0' or Path(p['manifest_path']).resolve().parent!=home
                            or patched_sha(home)!='5d5a09bef95a0c3791163b075509dddcd03c254b9b70c9870edff7f254e439c4'):
                        raise ValueError('Unreviewed Windows UIA patch')
                    key=(p['name'],p['version'])
                    graphs[key].add(rel or 'shell')
                    all_packages[key]=(p,'106c2b961215864d1c2e703ee63269c25c4e80a577ffb2c1017b9c17dcdf83a1')
                continue
            key=(p['name'],p['version'])
            checksum=locked[key]
            if p['source']!='registry+https://github.com/rust-lang/crates.io-index':
                raise ValueError('Unexpected Cargo registry')
            graphs[key].add(rel or 'shell')
            if key in all_packages and all_packages[key][1]!=checksum:raise ValueError('Dependency checksum mismatch')
            all_packages[key]=(p,checksum)
    return [(all_packages[k][0],all_packages[k][1],sorted(graphs[k])) for k in sorted(all_packages)]
def terms(package:dict)->Iterator[tuple[str,str]]:
    home=Path(package['manifest_path']).parent
    if not package['license']:raise ValueError('Missing license declaration')
    texts=0
    for top in sorted(home.iterdir()):
        if not re.match('^(LICENSE|LICENCE|COPYING|UNLICENSE|COPYRIGHT|NOTICE)',top.name,re.I):continue
        files=[top] if top.is_file() else sorted(top.rglob('*'))
        for file in files:
            if (not file.is_file() or file.is_symlink() or not file.resolve().is_relative_to(home.resolve())
                    or file.suffix.lower() in ('.xml','.json','.rs','.toml') or file.stat().st_size>512_000):continue
            text=file.read_text(encoding='utf-8-sig').strip()
            if text:
                texts+=1
                yield file.relative_to(home).as_posix(),text
    if texts:return
    # Some crates publish the license expression but omit the license files.
    # Keep the upstream copyright statement when one is available.
    if package['name']=='taffy' and package['version']=='0.16.1':
        yield 'upstream MIT, commit d0ab9cf7344d702d2d24774d31e5237bde989c14',(LICENSES/TAFFY).read_text('utf8').strip()
    elif package['name']=='seahash' and package['version']=='4.1.0':
        grant=(LICENSES/TAFFY).read_text('utf8')
        yield 'declared MIT, contributors as credited in the crate manifest',(
            'MIT License'+'\n\nCopyright (c) '+', '.join(package['authors'])+'\n\n'+grant[grant.index('Permission is hereby granted'):].strip())
    elif 'Apache-2.0' in package['license'] and 'AND' not in package['license']:
        # The GPUI file includes Zed's own copyright notice before the
        # license body. Do not attribute unrelated crates to that author.
        full=(LICENSES/APACHE).read_text('utf8')
        body=full[full.index('\nApache License\n'):].strip()
        if 'Version 2.0, January 2004' not in body or 'END OF TERMS AND CONDITIONS' not in body:
            raise ValueError('Apache-2.0 body missing')
        yield 'declared Apache-2.0 option',body
    else:raise ValueError(f"Review license for {package['name']} {package['version']}")
def assemble(dest):
    if dest.exists():raise FileExistsError(dest)
    dest.mkdir(parents=True)
    if sha((LICENSES/GPL).read_bytes())!='3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986':
        raise ValueError('Unexpected proxy notice')
    for name in [APACHE,GPL,TAFFY]:shutil.copyfile(LICENSES/name,dest/name)
    rust=Path(command('rustc.exe','--print','sysroot').strip())/'share/doc/rust/COPYRIGHT-library.html'
    shutil.copyfile(rust,dest/'Rust-library.html')
    packages=[]
    notices={}
    for p,checksum,where in graphs():
        parts=[]
        for name,s in terms(p):
            id=sha(s.encode())
            notices.setdefault(id,s)
            parts.append(dict(source=name,sha256=id))
        row=dict(name=p['name'],version=p['version'],license=p['license'],authors=p['authors'],
                package_sha256=checksum,url='https://crates.io/crates/'+p['name']+'/'+p['version'],
                notice=parts,graphs=where)
        if p['name']=='accesskit_windows' and p.get('source') is None:
            row.update(local_patch='Gracefully reject UI Automation geometry queries after HWND destruction',
                       patched_tree_sha256=patched_sha(Path(p['manifest_path']).parent),selected_license='MIT')
        url=p.get('repository')
        if url and trusted(url):row['repository']=url
        packages.append(row)
    (dest/'Cargo-Windows.json').write_text(json.dumps(packages,indent=1,ensure_ascii=False)+'\n',encoding='utf8',newline='\n')
    with (dest/'Cargo-notices.txt').open('w',encoding='utf8',newline='\n') as out:
        out.write('Zhi Browser 5 | Windows x64\n\n')
        out.write('Locked Rust dependency inventory including tooling, build and test dependencies.\n')
        out.write('It is a superset of components linked to the application. Each notice is printed once.\n')
        out.write('Full package provenance and notice SHA-256 values are listed in Cargo-Windows.json.\n\n')
        for p in packages:
            out.write(f"{p['name']} {p['version']}   {p['license']}\n")
            if 'local_patch' in p:out.write('  Local modification under MIT. '+p['local_patch']+'\n')
            if p['authors']:out.write('  '+', '.join(p['authors'])+'\n')
            for note in p['notice']:out.write(f"  {note['source']}  [{note['sha256']}]\n")
        for id,value in sorted(notices.items()):
            out.write('\n\n['+id+']\n\n'+value+'\n')
    (dest/'README.txt').write_text("""智浏览器 5.0 · Windows x64 本地测试构建

Chromium Embedded Framework 158.1.51-sol-158.3782+g726bb20
  Chromium 158.0.8127.108 · Windows 平台音视频解码
  https://github.com/sol-browser/cef/releases/tag/engine-158.1.51
  https://github.com/sol-browser/cef/tree/726bb2094dd03208b4d4a3bd867b59a24eba6db8
  使用 Sol CEF 的 Windows x64 构建，保留沙箱。解码能力取决于 Windows 组件与设备。
  https://github.com/chromiumembedded/cef
  同目录上一级保留 CEF-LICENSE.txt 和 CEF-CREDITS.html 原文。

GPUI 0.3.0
  https://github.com/zed-industries/gpui
  原生编辑器基于上游输入示例改写，保留 Apache-2.0 通知。
  其余 Rust 依赖声明见 Cargo-Windows.json 与 Cargo-notices.txt。
  Rust 标准库归属与原文见 Rust-library.html。
  Windows 字体由系统提供，安装包不携带字体文件。

Mihomo Meta v1.19.24 / windows-amd64 / with_gvisor
  单独的未修改可执行程序，来自项目随附资源。
  https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.24
  https://github.com/MetaCubeX/mihomo/tree/v1.19.24
  https://github.com/MetaCubeX/mihomo/archive/refs/tags/v1.19.24.tar.gz
  原许可证见 mihomo-v1.19.24-GPL-3.0.txt。
  本机验证不包含对外发布或商用授权审查。

此清单不授予对专有数据、商标或自选壁纸的额外使用权。
""",encoding='utf8',newline='\n')
    return dict(packages=len(packages),notices=len(notices))
if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('destination',type=Path)
    dest=p.parse_args().destination.resolve()
    if not dest.is_relative_to(ROOT/'tmp/v5'):p.error('staging root required')
    print(assemble(dest))
