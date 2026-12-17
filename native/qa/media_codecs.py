"""Silent, loopback-only HTML media regression. Requires ffmpeg with the fixture encoders.

Run on the non-input QA desktop with --src <runtime> --id <new-run-name>.
No remote files, credentials, speakers, browser flags or system preferences.
"""

import argparse
import json
import os
import re
import secrets
import shutil
import subprocess as sp
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import qa_cleanup
from desktop_guard import require_desktop

root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "native/data/qa"))
import owned

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--id", required=True)
parser.add_argument("--src", required=True, type=Path)
parser.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)
args = parser.parse_args()
if not __debug__ or require_desktop() != "background" or os.environ.get("ZHI_QA_KEEP_TEMP") == "1":
    raise RuntimeError("Media QA requires an isolated desktop and a disposable profile")
if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_-]{1,44}", args.id):
    parser.error("Use a unique evidence directory name")
out = root / "tmp/v5" / args.id
src = args.src.absolute()
assert out.resolve() == out and src.resolve() == src and (src / "zhi5.exe").is_file()
if not args.worker:
    out.mkdir()
    env = qa_cleanup.worker_env({**os.environ, "PYTHONDONTWRITEBYTECODE": "1"})
    res = owned.run(
        [
            sys.executable,
            "-B",
            "-X",
            "utf8",
            Path(__file__).resolve(),
            "--src",
            src,
            "--id",
            args.id,
            "--worker",
        ],
        env=env,
        cwd=root,
        log=out / "run.log",
        seconds=150,
    )
    res["scratch_removed"] = qa_cleanup.finish_job(out, env, res)
    (out / "job.json").write_text(json.dumps(res, indent=2), "utf8")
    print(res)
    assert not any(
        res[k] for k in ("exit_code", "timeout", "descendants_after_exit", "active_after_cleanup")
    )
    assert res["scratch_removed"] == 1
    sys.exit()

from window import Session

encoder = shutil.which("ffmpeg.exe")
if not encoder:
    raise RuntimeError("ffmpeg is required to generate the test sources")


def generate(args):
    return sp.check_output(
        [
            encoder,
            "-nostdin",
            "-threads",
            "1",
            "-hide_banner",
            "-loglevel",
            "error",
            *args,
            "pipe:1",
        ],
        creationflags=sp.CREATE_NO_WINDOW,
        stdin=sp.DEVNULL,
        timeout=20,
    )


v = ["-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24:duration=2"]
a = ["-f", "lavfi", "-i", "anullsrc=channel_layout=stereo:sample_rate=48000:duration=2"]
h = [
    "-c:v",
    "libx264",
    "-threads",
    "1",
    "-preset",
    "veryfast",
    "-profile:v",
    "high",
    "-level:v",
    "3.1",
    "-g",
    "24",
    "-pix_fmt",
    "yuv420p",
]
au = ["-c:a", "aac", "-b:a", "96k"]
frag = ["-movflags", "delay_moov+frag_keyframe+default_base_moof", "-f", "mp4"]
clips = {
    "H264": ('video/mp4; codecs="avc1.64001F"', generate(v + h + frag)),
    "AAC": ('audio/mp4; codecs="mp4a.40.2"', generate(a + au + frag)),
    "H264_AAC": (
        'video/mp4; codecs="avc1.64001F, mp4a.40.2"',
        generate([arg.replace("duration=2", "duration=16") for arg in v + a] + h + au + frag),
    ),
    "VP9": (
        'video/webm; codecs="vp9"',
        generate(
            v
            + [
                "-c:v",
                "libvpx-vp9",
                "-threads",
                "1",
                "-deadline",
                "realtime",
                "-cpu-used",
                "6",
                "-f",
                "webm",
            ]
        ),
    ),
    "AV1": (
        'video/mp4; codecs="av01.0.04M.08"',
        generate(
            v
            + ["-c:v", "libaom-av1", "-threads", "1", "-cpu-used", "8", "-crf", "38", "-g", "24"]
            + frag
        ),
    ),
    "VP8": (
        'video/webm; codecs="vp8"',
        generate(v + ["-c:v", "libvpx", "-threads", "1", "-deadline", "realtime", "-f", "webm"]),
    ),
    "H265": (
        'video/mp4; codecs="hvc1.1.6.L93.B0"',
        generate(
            v
            + [
                "-c:v",
                "libx265",
                "-x265-params",
                "pools=1:frame-threads=1:log-level=error:level-idc=3.1",
                "-tag:v",
                "hvc1",
                "-preset",
                "ultrafast",
            ]
            + frag
        ),
    ),
    "MP3": ("audio/mpeg", generate(a + ["-c:a", "libmp3lame", "-f", "mp3"])),
    "WAV": ("audio/wav", generate(a + ["-c:a", "pcm_s16le", "-f", "wav"])),
    "FLAC": ("audio/flac", generate(a + ["-c:a", "flac", "-f", "flac"])),
    "Vorbis": ('audio/ogg; codecs="vorbis"', generate(a + ["-c:a", "libvorbis", "-f", "ogg"])),
    "Opus": ('audio/webm; codecs="opus"', generate(a + ["-c:a", "libopus", "-f", "webm"])),
}
for tag, (mt, data) in clips.items():
    assert len(data) > 100
    if tag in ("H264", "H264_AAC"):
        ix = data.index(b"avcC")
        print("avc1." + data[ix + 5 : ix + 8].hex(), flush=True)
types = {k: m for k, (m, _) in clips.items()}
types.update(
    Baseline='video/mp4; codecs="avc1.42E01E"',
    Main='video/mp4; codecs="avc1.4D401F"',
    High='video/mp4; codecs="avc1.640028"',
    HEVC='video/mp4; codecs="hev1.1.6.L93.B0"',
)
types.update(
    Bili='video/mp4; codecs="avc1.42001E, mp4a.40.2"',
    BiliVideo='video/mp4; codecs="avc1.42001E"',
    BiliMSE='video/mp4; codecs="avc1.42E01E,mp4a.40.2"',
)
token = secrets.token_hex(16)
html = (
    r"""<!doctype html><meta charset="utf-8"><title>Media QA</title><body><script>
const types=TYPES, ms=window.MediaSource;
const send=data=>fetch('report',{method:'POST',body:JSON.stringify(data)});
async function play(tag,mode,bytes,type){
 const media=document.createElement(type.startsWith("audio")?'audio':'video');
 media.muted=true;media.volume=0;media.width=190;media.height=108;media.playsInline=true;
 document.body.append(media);
 const out={tag,mode,test:type.startsWith('audio')?'metadata':'playback'}; let url;
 try{
  let rejectError;
  const failure=new Promise((_,rej)=>rejectError=rej);
  media.onerror=()=>rejectError(Error('MediaError '+media.error?.code+' '+media.error?.message));
  const operation=async()=>{
   if(mode=='MSE'){
    const source=new MediaSource();
    const opened=new Promise(r=>source.onsourceopen=r);
    media.src=url=URL.createObjectURL(source);await opened;
    const sb=source.addSourceBuffer(type);
    await new Promise((r,e)=>{sb.onupdateend=r;sb.onerror=()=>e(Error('append error'));sb.appendBuffer(bytes)});
    source.endOfStream();
   }else media.src=url=URL.createObjectURL(new Blob([bytes],{type:type.split(';')[0]}));
   if(type.startsWith('audio')){
    media.preload='auto';
    if(media.readyState<1)await new Promise(r=>media.onloadedmetadata=r);
    out.metadata=media.duration>0;return;
   }
   const cutoff=tag==='H264_AAC'?12:0.32;
   await media.play();
   await new Promise(r=>{media.ontimeupdate=()=>{if(media.currentTime>=cutoff)r()}});
  };
  await Promise.race([operation(),failure,new Promise((_,e)=>setTimeout(()=>e(Error('timeout')),tag==='H264_AAC'?26000:8500))]);
 }catch(e){out.error=e.name+' '+e.message}
 out.seconds=media.currentTime;out.frames=media.getVideoPlaybackQuality?.().totalVideoFrames;out.width=media.videoWidth;out.dropped=media.getVideoPlaybackQuality?.().droppedVideoFrames;
 out.decodedAudioBytes=media.webkitAudioDecodedByteCount;
 out.ok=!out.error&&(type.startsWith('audio')?out.metadata:out.seconds>=0.32&&out.frames>out.dropped&&out.width>0);
 media.onerror=null;media.pause();media.removeAttribute('src');media.load();media.remove();if(url)URL.revokeObjectURL(url);
 return out;
}
(async()=>{
 let caps={};for(const [k,t] of Object.entries(types)){let el=document.createElement(t.startsWith('audio')?'audio':'video');caps[k]={direct:el.canPlayType(t),mse:ms?.isTypeSupported(t)}}
 await send({caps});
 let acheck={};const ac=new OfflineAudioContext(2,48000,48000);
 for(const tag of ['AAC','Opus','Vorbis','MP3','WAV','FLAC']){
  let bytes=await (await fetch(tag)).arrayBuffer();
  try {const b=await ac.decodeAudioData(bytes);acheck[tag]={duration:b.duration,samples:b.length}}catch(e){acheck[tag]={error:e.name+' '+e.message}}
 }
 await send({offlineAudio:acheck});
 const checks=[];
 for(const tag of TAGS){
  const bytes=await (await fetch(tag)).arrayBuffer();
  const modes=['WAV','FLAC','Vorbis','MP3'].includes(tag)?['direct']:['direct','MSE'];
  checks.push(await Promise.all(modes.map(mode=>play(tag,mode,bytes,types[tag]))));
  await send({progress:checks.flat()});
 }
 await send({checks:checks.flat()});
})().catch(e=>send({fatal:e.toString()}))</script>""".replace("TYPES", json.dumps(types))
    .replace("TAGS", json.dumps(list(clips)))
    .encode()
)
done = threading.Event()
result = {"formats": types, "runtime": src.name}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        key = self.path.removeprefix("/" + token + "/")
        if key == "":
            mime, data = "text/html", html
        elif key in clips:
            mime, data = clips[key]
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", mime.split(";")[0])
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        if self.path != "/" + token + "/report":
            self.send_error(404)
            return
        obj = json.loads(self.rfile.read(min(int(self.headers["Content-Length"]), 32768)))
        result.update(obj)
        self.send_response(204)
        self.end_headers()
        (out / "media.json").write_text(json.dumps(result, indent=2), "utf8")
        if "checks" in obj or "fatal" in obj:
            done.set()


with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    t = threading.Thread(target=server.serve_forever, daemon=True)
    t.start()
    try:
        with Session(
            src,
            out,
            args=["http://127.0.0.1:" + str(server.server_port) + "/" + token + "/"],
            trace=False,
        ) as app:
            for _ in range(180):
                if done.wait(0.5) or app.proc.poll() != None:
                    break
            assert done.is_set() and len(result["checks"]) == 2 * len(clips) - 4, str(
                result.get("fatal", "timeout")
            )
            for row in result["checks"]:
                print(row, flush=True)
            assert result["caps"]["Bili"]["direct"] and result["caps"]["BiliMSE"]["mse"]
            # Check actual output and the media-session lifecycle, not just canPlayType.
            assert all(row["ok"] for row in result["checks"])
            for row in result["checks"]:
                if row["tag"] == "H264_AAC":
                    assert row["seconds"] >= 12 and row["decodedAudioBytes"] > 0
                    assert row["frames"] - row["dropped"] > 48
            assert all(sample.get("samples", 0) > 0 for sample in result["offlineAudio"].values())
    finally:
        server.shutdown()
        t.join()
