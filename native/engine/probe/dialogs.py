"""Optional, foreground-idle-only QA of the *probe's own* common dialogs.

Never enumerate the desktop. The driver can only address the existing fixture
PID, a dialog owned by its window, and its own verified controls. Print is
cancel-only. The file must be new, inside one newly created fixture run.
"""
import ctypes as C
from ctypes import wintypes as W
import hashlib
from pathlib import Path
import time

import psutil
from win_fixture import U, classname, process

PAYLOAD=b'Zhi browser synthetic download fixture. No personal information.\r\n'*16384
CALLBACK=C.WINFUNCTYPE(W.BOOL,W.HWND,W.LPARAM)
U.EnumThreadWindows.argtypes=[W.DWORD,CALLBACK,W.LPARAM]
U.EnumChildWindows.argtypes=[W.HWND,CALLBACK,W.LPARAM]
U.GetAncestor.argtypes=[W.HWND,W.UINT]
U.GetAncestor.restype=W.HWND
U.GetParent.argtypes=[W.HWND]
U.GetDlgItem.argtypes=[W.HWND,C.c_int]
U.GetDlgCtrlID.argtypes=[W.HWND]
U.SendMessageTimeoutW.argtypes=[W.HWND,W.UINT,W.WPARAM,W.LPARAM,W.UINT,W.UINT,C.POINTER(C.c_size_t)]
U.SendMessageTimeoutW.restype=C.c_ssize_t


def wait_for(test, timeout=12):
    until=time.monotonic()+timeout
    while time.monotonic()<until:
        value=test()
        if value:return value
        time.sleep(.05)
    raise RuntimeError('Owned fixture dialog or expected control was unavailable')


def dialogs(ui):
    assert ui.d.proc.poll() is None and ui.pid==ui.d.proc.pid
    result=[]
    @CALLBACK
    def collect(h,_):
        if process(h)==ui.pid and U.IsWindowVisible(h) and classname(h)=='#32770':
            if U.GetAncestor(h,3)==ui.parent:result.append(h)
        return True
    for thread in psutil.Process(ui.pid).threads():
        if ui.d.proc.poll() is not None:break
        U.EnumThreadWindows(thread.id,collect,0)
    return result


def owned(ui):
    windows=dialogs(ui)
    if not windows:return None
    assert len(windows)==1,'Several fixture dialogs are active. Refusing a guessed interaction.'
    return windows[0]


def name_control(ui,dlg):
    result=[]
    @CALLBACK
    def candidate(h,_):
        if process(h)!=ui.pid or not U.IsWindowVisible(h) or not U.IsWindowEnabled(h):return True
        if classname(h)!='Edit':return True
        current=h
        while current and current!=dlg and process(current)==ui.pid:
            if U.GetDlgCtrlID(current) in (0x480,0x47c):
                result.append(h)
                break
            current=U.GetParent(current)
        return True
    U.EnumChildWindows(dlg,candidate,0)
    return result[0] if len(result)==1 else None


def send_control(ui,dlg,control,msg,wp=0,lp=0):
    assert owned(ui)==dlg and U.IsChild(dlg,control)
    ui.assert_owner(control)
    output=C.c_size_t()
    if not U.SendMessageTimeoutW(control,msg,wp,lp,2,1500,C.byref(output)):
        raise RuntimeError('Fixture control stopped responding')
    return output.value


def cancel(ui,dlg):
    if dlg in dialogs(ui):
        ui.send(dlg,0x10)
        wait_for(lambda:dlg not in dialogs(ui))


def choose_new_text_file(ui,dlg,destination):
    run=ui.d.run.resolve(strict=True)
    expected=Path(__file__).resolve().parents[3]/'tmp/v5/cef/runs'
    assert run.parent==expected.resolve(strict=True)
    assert destination.parent==run and destination.name in ('native-result.txt','native-race.txt')
    assert not destination.exists() and not destination.is_symlink()
    edit=wait_for(lambda:name_control(ui,dlg),3)
    text=C.create_unicode_buffer(str(destination))
    assert send_control(ui,dlg,edit,0x000c,0,C.addressof(text))
    echo=C.create_unicode_buffer(len(text)+8)
    send_control(ui,dlg,edit,0x000d,len(echo),C.addressof(echo))
    assert echo.value==text.value,'Filename control did not retain the exact fixture destination'
    confirm=U.GetDlgItem(dlg,1)
    assert confirm and classname(confirm)=='Button' and U.IsWindowEnabled(confirm)
    assert not destination.exists() and not destination.is_symlink()
    assert U.IsChild(dlg,confirm) and owned(ui)==dlg
    ui.send(confirm,0xf5)
    wait_for(lambda:dlg not in dialogs(ui),5)


def policy(d,summary,site):
    """Exercise policy acknowledgement without initiating any download."""
    hashes=[hashlib.sha256((site+'/native.txt?case='+kind).encode()).hexdigest()
            for kind in ('saved','canceled')]
    def send(items,event='download_policy'):
        start=len(d.events)
        d.command('download_block',tab=1,env=1,sha256=items)
        result=d.wait(event,1,start=start)
        assert result['env']==1
        if event=='download_policy':
            assert result['data']=={'count':len(set(items))}
    send(hashes)
    send([hashes[1],hashes[1]])
    send(['G'*64],'error')
    send([])
    send([hashes[0]])
    send([])
    summary['checks'].append('tab-scoped digest policy validation, deduplication, clear and replacement without save dialogs')


def verify(d,summary,ui,site):
    d.navigate(1,site+'/download-links','native downloads')
    destination=d.run.resolve(strict=True)/'native-result.txt'
    assert not destination.exists()
    active=hashlib.sha256((site+'/native.txt?case=saved').encode()).hexdigest()
    def duplicate():
        start=len(d.events)
        ui.web_click(1,48,32)
        try:
            e=d.wait('download_blocked',1,start=start,timeout=5)
            assert e['env']==1 and e['data'].get('sha256')==active and e['data'].get('message')
            assert set(e['data'])=={'sha256','message'} and not dialogs(ui)
        finally:
            if dialog:=owned(ui):cancel(ui,dialog)
    def hashes(values):
        start=len(d.events)
        d.command('download_block',tab=1,env=1,sha256=values)
        d.wait('download_policy',1,lambda e:e['data']['count']==len(values),start=start)
    hashes([active])
    d.command('download_block',tab=1,env=2,sha256=[])
    duplicate()
    hashes([])
    hashes([active])
    duplicate()
    hashes([])
    assert not destination.exists()
    for which,point in [('saved',32),('canceled',96),('collision',160)]:
        assert not dialogs(ui)
        start=len(d.events)
        ui.web_click(1,48,point)
        dlg=wait_for(lambda:owned(ui))
        try:
            source=site+'/native.txt?case='+which
            key=hashlib.sha256(source.encode()).hexdigest()
            first=d.wait('download',1,lambda e:e['data'].get('sha256')==key,start=start)
            index=first['data']['id']
            assert index and first['env']==1 and first['doc'] and 'url' not in first['data']
            def match(e):
                return (e['data'].get('id')==index and e['doc']==first['doc'] and e['env']==1 and
                        e['data'].get('sha256')==key and 'url' not in e['data'])
            if which=='saved':
                choose_new_text_file(ui,dlg,destination)
                d.wait('download',1,lambda e:match(e) and e['data']['status']=='running' and
                       e['data']['received']>0 and e['data']['path']==str(destination),start=start)
                d.command('download',tab=1,id=index,action='pause')
                d.wait('download',1,lambda e:match(e) and e['data']['status']=='paused',start=start)
                duplicate()
                d.command('download',tab=1,id=index,action='resume')
                done=d.wait('download',1,lambda e:match(e) and e['data']['status']=='complete',
                            start=start,timeout=38)
                assert Path(done['data']['path'])==destination
                assert destination.read_bytes()==PAYLOAD
            elif which=='collision':
                race=destination.with_name('native-race.txt')
                choose_new_text_file(ui,dlg,race)
                d.wait('download',1,lambda e:match(e) and e['data']['status']=='running' and
                       e['data']['received']>0 and e['data']['path']==str(race),start=start)
                with race.open('xb') as handle:handle.write(b'written after confirmation')
                failed=d.wait('download',1,lambda e:match(e) and e['data']['status']=='failed',
                              start=start,timeout=38)
                recovery=Path(failed['data']['path'])
                assert race.read_bytes()==b'written after confirmation' and destination.read_bytes()==PAYLOAD
                assert recovery.parent==race.parent and recovery.suffix.casefold()=='.tmp' and recovery.read_bytes()==PAYLOAD
            else:
                cancel(ui,dlg)
                d.wait('download',1,lambda e:match(e) and e['data']['status'] in ('canceled','failed'),
                       start=start)
                assert destination.read_bytes()==PAYLOAD
        finally:
            cancel(ui,dlg)
    summary['native_sha256']=hashlib.sha256(destination.read_bytes()).hexdigest()
    summary['checks'].append('CEF owned save dialog, request identity, public and native duplicate checks, pause/resume, cancel, atomic late collision and payload hash')
    assert not dialogs(ui)
    d.command('act',tab=1,action='print')
    dialog=wait_for(lambda:owned(ui))
    cancel(ui,dialog)
    summary['checks'].append('owned print dialog opens and cancels; no print job submitted')
