"""Variable frame-rate recording of only an isolated Zhi test window.
Initial texture bounds stay fixed, with a CSV of capture times and true size.
The helper refuses other executables. The driver checks the disposable root too.
"""
from window import *
import struct,shutil

class Clip:
    def __init__(self,app,name,fps=14,limit=75):
        self.app=app;self.name=name;self.fps=fps;self.limit=limit
    def __enter__(self):
        app=self.app
        assert capture.checked_pid(app.hwnd)==app.proc.pid and app.owns(app.hwnd)
        assert app.profile.resolve().is_relative_to(TMP.resolve())
        self.path=app.folder/(self.name+'.mp4')
        self.csv=app.folder/(self.name+'-frame-times.csv')
        assert not self.path.exists()
        self.stderr=self.csv.open('wb')
        self.stderr.write(b'frame,ms,texture_width,texture_height,content_width,content_height\n')
        self.stderr.flush()
        command=capture.command(app.hwnd,app.proc.pid,self.fps,self.limit)
        self.source=subprocess.Popen(command,
            stdout=subprocess.PIPE,stdin=subprocess.PIPE,stderr=self.stderr,bufsize=0,creationflags=subprocess.CREATE_NO_WINDOW)
        raw=self.source.stdout.read(8)
        if not raw or len(raw)!=8:
            self.source.terminate();self.source.wait(6);self.stderr.close()
            raise RuntimeError('no test window stream')
        w,h=struct.unpack('<II',raw)
        self.log=(app.folder/(self.name+'-encode.log')).open('wb')
        try:
            args=[shutil.which('ffmpeg'),'-hide_banner','-nostdin','-loglevel','error',
                '-f','rawvideo','-pixel_format','bgra','-video_size',f'{w}x{h}','-framerate','60',
                '-use_wallclock_as_timestamps','1','-i','pipe:0','-an','-vf','pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0,format=yuv420p',
                '-fps_mode','vfr','-c:v','libx264','-crf','18','-threads','2','-preset','ultrafast',
                '-movflags','+faststart','-n',self.path]
            self.encoder=subprocess.Popen(args,stdin=self.source.stdout,stderr=self.log,
                stdout=subprocess.DEVNULL,creationflags=subprocess.CREATE_NO_WINDOW|subprocess.BELOW_NORMAL_PRIORITY_CLASS)
        except Exception:
            self.source.terminate();self.source.wait(6);self.stderr.close();self.log.close()
            raise
        self.source.stdout.close()
        app.report('recording',file=self.path.name,fps_cap=self.fps,capture_size=[w,h],
                   backend='PrintWindow' if command[0]==sys.executable else 'WGC')
        return self
    def __exit__(self,exc,*_):
        try:
            try:self.source.stdin.close()
            except BrokenPipeError:pass
            self.source.wait(18)
            self.encoder.wait(20)
        finally:
            for proc in [self.source,self.encoder]:
                if proc.poll() is None:proc.kill();proc.wait(5)
            self.stderr.close();self.log.close()
        if exc is not None:return
        assert self.source.returncode==0 and self.encoder.returncode==0,self.log.name
        info=json.loads(subprocess.check_output([shutil.which('ffprobe'),'-v','error','-show_entries',
            'stream=nb_frames,duration,width,height','-of','json',self.path],creationflags=subprocess.CREATE_NO_WINDOW))['streams'][0]
        stamps=[int(l.split(',')[1]) for l in self.csv.read_text('utf8').splitlines()[1:]]
        assert len(stamps)==int(info['nb_frames'])>1
        self.app.report('video',file=self.path.name,**info,largest_gap_ms=max(b-a for a,b in zip(stamps,stamps[1:])),
            measured_seconds=(stamps[-1]-stamps[0])/1000)
def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,default=TMP/'dev')
    p.add_argument('--run',type=Path);p.add_argument('--fps',type=int,default=12)
    p.add_argument('--width',type=int,default=1280);p.add_argument('--height',type=int,default=760)
    a=p.parse_args()
    with Session(a.src,a.run) as app:
        app.resize(a.width,a.height)
        with Clip(app,'home-motion',a.fps):
            time.sleep(.7)
            app.click('ToggleHome')
            app.type('双风格查阅')
            app.click('ToggleHome')
            app.click('Tool(Style)')
            app.click('Pick(Style)',2)
            app.clear_layers()
            app.state(lambda s:s['style']=='Elegant')
            app.click('Show(Create)')
            app.type('灵感收藏')
            app.key('enter')
            app.state(lambda s:s['ws']!=1)
            app.click('Space(1)')
            app.state(lambda s:s['ws']==1)
            time.sleep(.6)
if __name__=='__main__':main()
