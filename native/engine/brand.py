"""Customize resources on an unsigned *copy* of the pinned CEF bootstrap.

No program entry point, executable section, manifest, library or SDK file is
replaced. Release signing, if configured, is performed after this build step.
"""
from __future__ import annotations
import argparse
import ctypes as C
from ctypes import wintypes as W
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import tempfile

BOOTSTRAP='9276dd95368eec72db195b27ab28c712b89defd6801c0845ddbb6445e71ed00b'
ICON='fb3b399d8907cb3267293861437e4fa8a952410d1f00e07cfe021c9d495f1637'
LANG=1033
GROUPS=(101,32512)
K=C.WinDLL('kernel32',use_last_error=True)


def winapi(name,returns,*args):
    fn=getattr(K,name)
    fn.argtypes=args
    fn.restype=returns
    return fn


begin=winapi('BeginUpdateResourceW',W.HANDLE,W.LPCWSTR,W.BOOL)
update=winapi('UpdateResourceW',W.BOOL,W.HANDLE,W.LPVOID,W.LPVOID,W.WORD,W.LPVOID,W.DWORD)
end=winapi('EndUpdateResourceW',W.BOOL,W.HANDLE,W.BOOL)
load=winapi('LoadLibraryExW',W.HANDLE,W.LPCWSTR,W.HANDLE,W.DWORD)
find=winapi('FindResourceExW',W.HANDLE,W.HANDLE,W.LPVOID,W.LPVOID,W.WORD)
resource=winapi('LoadResource',W.HANDLE,W.HANDLE,W.HANDLE)
lock=winapi('LockResource',W.LPVOID,W.HANDLE)
size=winapi('SizeofResource',W.DWORD,W.HANDLE,W.HANDLE)
free=winapi('FreeLibrary',W.BOOL,W.HANDLE)


def check(value):
    if not value:
        raise C.WinError(C.get_last_error())
    return value


def require(test,message):
    if not test:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def sections(raw):
    """Check PE32+ entry point, executable contents and non-resource payload."""
    off=struct.unpack_from('<I',raw,60)[0]
    signature,machine,count=struct.unpack_from('<IHH',raw,off)
    opt=off+24
    optional=struct.unpack_from('<H',raw,off+20)[0]
    require((signature,machine,optional)==(0x4550,0x8664,240),'Expected x64 bootstrap')
    require(struct.unpack_from('<II',raw,opt+112+4*8)==(0,0),'Refusing to modify signed code')
    result={'entry':struct.unpack_from('<I',raw,opt+16)[0]}
    for i in range(count):
        section=opt+optional+40*i
        name,sz,rva,n,p=struct.unpack_from('<8sIIII',raw,section)
        name=name.rstrip(b'\0').decode('ascii')
        if name=='.rsrc':
            continue
        require(p+n<=len(raw) and name not in result,'Unexpected section table')
        flags=struct.unpack_from('<I',raw,section+36)[0]
        # Resource expansion moves the relocation directory. Its actual
        # page relocation records must not change.
        result[name]=(None if name=='.reloc' else rva,sz,flags,digest(raw[p:p+n]))
    require('.text' in result and '.reloc' in result,'Missing bootstrap sections')
    return result


def read_resources(path,keys):
    # Load only as a read-only data file, never execute the target.
    module=check(load(str(path),None,0x40 | 0x20))
    try:
        output={}
        for kind,index in keys:
            item=check(find(module,kind,index,LANG))
            count=check(size(module,item))
            output[kind,index]=C.string_at(check(lock(check(resource(module,item)))),count)
        return output
    finally:
        check(free(module))


def patch(path,entries):
    handle=check(begin(str(path),False))
    try:
        for (kind,index),data in entries.items():
            check(update(handle,kind,index,LANG,data,len(data) if data else 0))
    except BaseException:
        end(handle,True)
        raise
    check(end(handle,False))


def string(value):
    return (value+'\x00').encode('utf-16-le')


def pad(raw):
    return raw+b'\0'*(-len(raw)%4)


def block(key,value=b'',children=()):
    text=isinstance(value,str)
    data=string(value) if text else value
    kind=int(text or not data)
    size=len(data)//2 if text else len(data)
    raw=pad(struct.pack('<HHH',0,size,kind)+string(key))+data
    for child in children:
        raw=pad(raw)+child
    return struct.pack('<H',len(raw))+raw[2:]


def version_info(version):
    # Identical order and component limits to installer/build.ps1 Get-ZhiVersion.
    match=re.fullmatch(r'(5)\.(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})(?:-(alpha|beta|rc)\.(0|[1-9][0-9]{0,4}))?',version)
    require(match,'Expected a release version or alpha.N, beta.N, rc.N')
    major,minor,patch_version=map(int,match.groups()[:3])
    counter=int(match[5] or 0)
    require(counter<=15999,'Pre-release counter exceeds Windows file-version range')
    build={'alpha':0,'beta':16000,'rc':32000,None:48000}[match[4]]+counter
    parts=(major,minor,patch_version,build)
    require(max(parts)<=65535,'Version component exceeds 16 bits')
    high=(major<<16)|minor
    low=(patch_version<<16)|build
    title=f'智浏览器 {major}.{minor}'
    file_version='.'.join(map(str,parts))
    fields={
        'FileDescription':title,
        'FileVersion':file_version,
        'InternalName':'zhi5',
        'LegalCopyright':'Copyright (C) 2026 The Chromium Embedded Framework Authors',
        'OriginalFilename':'zhi5.exe',
        'ProductName':title,
        'ProductVersion':version,
    }
    info=struct.pack('<13I',0xfeef04bd,0x10000,high,low,high,low,0x3f,2 if match[4] else 0,
                     0x40004,1,0,0,0)
    table=block('040904B0',children=[block(k,v) for k,v in fields.items()])
    strings=block('StringFileInfo',children=[table])
    variables=block('VarFileInfo',children=[block('Translation',struct.pack('<HH',LANG,1200))])
    return block('VS_VERSION_INFO',info,[strings,variables]),file_version


def icons(data):
    require(digest(data)==ICON,'Application icon does not match the pinned source')
    reserved,kind,count=struct.unpack_from('<HHH',data)
    require((reserved,kind,count)==(0,1,7),'Expected seven image sizes')
    group=data[:6]
    result={}
    for i in range(count):
        width,height,palette,empty,planes,bits,n,off=struct.unpack_from('<BBBBHHII',data,6+i*16)
        require(width==height and off+n<=len(data) and bits==32,'Invalid icon image')
        group+=struct.pack('<BBBBHHIH',width,height,palette,empty,planes or 1,bits,n,i+1)
        result[3,i+1]=data[off:off+n]
    for index in GROUPS:
        result[14,index]=group
    result[3,8]=None
    return result


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--source',type=Path,required=True)
    parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--version',required=True)
    args=parser.parse_args()
    source=args.source.resolve(strict=True)
    target=args.output.absolute()
    require(source.name=='bootstrap.exe' and target.name=='zhi5.exe','Expected bootstrap.exe and zhi5.exe')
    require(not target.is_symlink() and source.parent!=target.parent.resolve(strict=True),'Refusing to edit SDK files')
    raw=source.read_bytes()
    require(digest(raw)==BOOTSTRAP,'Unexpected upstream bootstrap SHA-256')
    original=sections(raw)
    old=read_resources(source,[(14,32512),(24,1)])
    require(struct.unpack_from('<HHH',old[14,32512])==(0,1,8),'Unexpected upstream icon layout')
    changes=icons((Path(__file__).resolve().parents[2]/'icon.ico').read_bytes())
    changes[16,1],file_version=version_info(args.version)
    with tempfile.TemporaryDirectory(dir=target.parent,prefix='.zhi-bootstrap-') as work:
        temp=Path(work)/'zhi5.exe'
        temp.write_bytes(raw)
        patch(temp,changes)
        final=temp.read_bytes()
        after=sections(final)
        require(original==after,'Unexpected change outside PE resources: '+
                str([k for k in original if original[k]!=after.get(k)]))
        expected={key:v for key,v in changes.items() if v is not None}
        expected[24,1]=old[24,1]
        require(read_resources(temp,expected)==expected,'Icon, version or original manifest verification failed')
        require(digest(source.read_bytes())==BOOTSTRAP,'Source changed during build')
        os.replace(temp,target)
    print(json.dumps(dict(bootstrap=BOOTSTRAP,text=original['.text'][-1],manifest=digest(old[24,1]),
                          result=digest(final),product=args.version,file=file_version,groups=GROUPS,
                          signed=False)))


if __name__=='__main__':
    main()
