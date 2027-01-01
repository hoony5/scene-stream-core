"""FS-36 native replay: synthesize known fixture speech, deterministic noise; no microphone/Siri claims."""
import array,json,math, pathlib,random,re,statistics,subprocess,sys,tempfile
root=pathlib.Path(__file__).resolve().parents[1]
before,after,db,model,pcm=[str(pathlib.Path(v).resolve()) for v in sys.argv[1:6]]
small=str(pathlib.Path(sys.argv[6]).resolve()) if len(sys.argv)>6 else None
def load(path):
    a=array.array("f");a.frombytes(pathlib.Path(path).read_bytes());return a
def norm(s):
    return re.sub(r"[^\w]","",s).lower()
def run(exe,path,opts=(),model_path=model):
    p=subprocess.run(["/usr/bin/time","-l",exe,"--fixture",db,model_path,str(path),*opts],text=True,capture_output=True,timeout=45)
    if p.returncode not in (0,1):raise RuntimeError(f"fixture initialization/CLI error {p.returncode}: {p.stderr[-1000:]}")
    details={}
    previews=0
    for line in p.stdout.splitlines():
        fields=line.split(" ",3)
        if len(fields)<3:continue
        kind,a,b=fields[:3];d=fields[3] if len(fields)>3 else ""
        if kind in ("preview","preview_update"):
            previews+=1
            if kind=="preview":details["first_preview_ms"]=float(a)
        if kind=="endpoint":details.update(endpoint=d or "legacy_vad",onset_to_endpoint_ms=float(a),last_voice_endpoint_ms=float(b))
        if kind in ("final","failed","incomplete"):details.update(state=kind,endpoint_final_ms=float(a),last_voice_final_ms=float(b),text=d.split(" | ")[0].strip())
    details.update(exit=p.returncode,preview_updates=previews,rss_bytes=int(re.search(r"(\d+)\s+maximum resident set size",p.stderr)[1]))
    return details
def noise(n,amp,seed=42):
    rand=random.Random(seed);return array.array("f",(rand.uniform(-amp,amp) for _ in range(n)))
def make(s,pre,tail,amp,tail_amp=None):
    leading=noise(pre,amp);body=noise(len(s),amp,43);body=array.array("f",(max(-1,min(1,x+y)) for x,y in zip(s,body)))
    return leading+body+noise(tail,amp if tail_amp is None else tail_amp,44)
def save(p,a):p.write_bytes(a.tobytes());return p
with tempfile.TemporaryDirectory() as temp:
    d=pathlib.Path(temp);speech=load(pcm);truth="화면 상태 알려줘"
    clean=save(d/"clean.f32",make(speech,5120,16000,0))
    noisy=save(d/"noisy.f32",make(speech,5120,158400-5120-len(speech),.029))
    rising=save(d/"rising.f32",make(speech,5120,158400-5120-len(speech),.001,.09))
    silence=save(d/"silence.f32",noise(16000,0))
    rows=[]
    for _ in range(3):
      for label,path in [("clean",clean),("sustained_noise",noisy)]:
        for name,exe,opts in [("before",before,()),("after",after,("--calibrate",))]:
          r=run(exe,path,opts);r.update(mode=name,fixture=label,correct=r.get("state")=="final" and norm(r.get("text",""))==norm(truth));rows.append(r); print(json.dumps(r,ensure_ascii=False),flush=True)
    for label,path,opts,expected in [("sim_external",rising,("--calibrate","--endpoint-ms=2400"),"final"),("capacity",rising,("--calibrate",),"incomplete"),("silence",silence,("--calibrate",),"failed")]:
      r=run(after,path,opts);r.update(fixture=label,mode="after",expected=expected,correct=r.get("state")==expected);rows.append(r);print(json.dumps(r,ensure_ascii=False),flush=True)
    # Additional independently labelled phrases, same synthetic input for each installed model.
    if small:
      for i,text in enumerate(["판교에서 회의 일정 확인해","테스트 실행하고 빌드 준비해","화면 상태 알려줘"]):
        a=d/f"ko{i}.aiff"; raw=d/f"ko{i}.raw"
        subprocess.run(["say","-v","Yuna","-o",str(a),text],check=True)
        subprocess.run(["ffmpeg","-hide_banner","-loglevel","error","-y","-i",str(a),"-ar","16000","-ac","1","-f","f32le",str(raw)],check=True)
        p=save(d/f"ko{i}.f32",make(load(raw),5120,16000,0))
        for label,m in [("base",model),("small",small)]:
          r=run(after,p,("--calibrate",),m);r.update(fixture=f"tts{i}",mode=label,reference=text,correct=r.get("state")=="final" and norm(r.get("text",""))==norm(text));rows.append(r);print(json.dumps(r,ensure_ascii=False),flush=True)
    for group in ("clean","sustained_noise"):
      for mode in ("before","after"):
        rr=[r for r in rows if r["fixture"]==group and r["mode"]==mode]; finals=[r for r in rr if r.get("state")=="final"]
        print(json.dumps({"summary":group,"mode":mode,"n":len(rr),"correct":sum(r["correct"] for r in rr),"finals":len(finals),"median_rss_bytes":statistics.median(r["rss_bytes"] for r in rr),"median_endpoint_final_ms":statistics.median(r["endpoint_final_ms"] for r in finals) if finals else None,"median_first_preview_ms":statistics.median(r["first_preview_ms"] for r in rr if "first_preview_ms" in r) if any("first_preview_ms" in r for r in rr) else None},ensure_ascii=False),flush=True)
