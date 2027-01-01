import hashlib
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import time
import unittest
sys.path.insert(0,str(pathlib.Path(__file__).resolve().parents[1]/"examples"))
from job_space import Job,inspect_jobs,TTL
from install_local import install,ensure_dependencies

@unittest.skipUnless(os.name=="posix","POSIX lease adapter")
class JobLifecycle(unittest.TestCase):
    def test_success_capacity_and_symlink_preservation(self):
        with tempfile.TemporaryDirectory() as d:
            root=pathlib.Path(d)/"jobs"
            outside=pathlib.Path(d)/"outside";outside.mkdir();(outside/"keep").write_text("untouched")
            for _ in range(100):
                with Job("test",root) as job:
                    (job.path/"pcm.wav").write_bytes(b"test")
                    (job.path/"link").symlink_to(outside,target_is_directory=True)
                    rows=inspect_jobs(root,"gc",now=int(time.time())+TTL+1)
                    self.assertEqual(rows[0]["state"],"active")
                self.assertFalse(job.path.exists())
            self.assertEqual(inspect_jobs(root),[])
            self.assertEqual((outside/"keep").read_text(),"untouched")
            fake=root/("a"*32);fake.symlink_to(outside,target_is_directory=True)
            self.assertEqual(inspect_jobs(root,"purge",fake.name)[0]["state"],"unverified_preserved")
            self.assertTrue(fake.is_symlink())
    def test_crash_and_lease(self):
        with tempfile.TemporaryDirectory() as d:
            root=pathlib.Path(d)/"jobs"
            code="""import os,sys,subprocess
sys.path.insert(0,sys.argv[1])
from job_space import Job
j=Job('test',sys.argv[2])
p=subprocess.Popen(['/bin/sleep','1'],pass_fds=(j.fd,),stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
j.attach_child(p.pid)
print(j.id,flush=True)
os._exit(0)
"""
            script_dir=str(pathlib.Path(__file__).resolve().parents[1]/"examples")
            orphan=subprocess.check_output([sys.executable,"-c",code,script_dir,str(root)],text=True).strip()
            self.assertIn(inspect_jobs(root,"gc",now=int(time.time())+TTL+1)[0]["state"],("active","child_active"))
            for _ in range(50):
                row=inspect_jobs(root,"gc",now=int(time.time())+TTL+1)[0]
                if row["state"]=="removed":break
                time.sleep(.1)
            self.assertEqual(row["state"],"removed")
            self.assertFalse((root/orphan).exists())
    def test_crash_without_child_and_failure(self):
        with tempfile.TemporaryDirectory() as d:
            root=pathlib.Path(d)/"jobs"
            script_dir=str(pathlib.Path(__file__).resolve().parents[1]/"examples")
            code="import os,sys;sys.path.insert(0,sys.argv[1]);from job_space import Job;j=Job('pcm',sys.argv[2]);print(j.id,flush=True);os._exit(0)"
            orphan=subprocess.check_output([sys.executable,"-c",code,script_dir,str(root)],text=True).strip()
            self.assertEqual(inspect_jobs(root)[0]["state"],"abandoned")
            self.assertEqual(inspect_jobs(root,"purge",orphan)[0]["state"],"removed")
            with self.assertRaises(RuntimeError):
                with Job("test",root):raise RuntimeError("injected failure")
            self.assertEqual(inspect_jobs(root),[])
    def test_atomic_verified_install(self):
        with tempfile.TemporaryDirectory() as d:
            root=pathlib.Path(d)/"tools";artifact=pathlib.Path(d)/"tool"
            artifact.write_bytes(b"fixture verified artifact")
            digest=hashlib.sha256(artifact.read_bytes()).hexdigest()
            self.assertEqual(install(root,"fixture","1",artifact,digest)["state"],"installed")
            self.assertEqual(install(root,"fixture","1",artifact,digest)["state"],"already_installed")
            with self.assertRaises(ValueError):install(root,"fixture","2",artifact,"0"*64)
            self.assertFalse((root/"fixture@2").exists())
            self.assertEqual(inspect_jobs(root/".stage"),[])
            self.assertEqual((root/"fixture@1"/"tool").read_bytes(),artifact.read_bytes())
            plan={"state":"dependency_plan","execution":"unbound","dependencies":[{"id":"fixture2","state":"missing_or_unknown"},{"id":"other","state":"missing_or_unknown"}]}
            rows=ensure_dependencies(plan,{"fixture2":{"version":"1","artifact":str(artifact),"sha256":digest}},root)
            self.assertEqual([x["state"] for x in rows],["installed","approval_required"])

    def test_tts_intermediates_and_published_output(self):
        from mission_runner import StatusTTS
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as d:
            root=pathlib.Path(d)
            model=root/"model";model.write_bytes(b"fixture")
            binary=root/"tts-fixture"
            binary.write_text("#!"+sys.executable+"\nimport sys,wave\np=sys.argv[sys.argv.index('--tts-output')+1]\nwith wave.open(p,'wb') as w:\n w.setparams((1,2,16000,0,'NONE',''));w.writeframes(b'\\x00\\x00'*160)\n")
            binary.chmod(0o700)
            with patch.dict(os.environ,{"SCENE_STREAM_JOB_ROOT":str(root/"jobs")}):
                reporter=StatusTTS(None,binary,model,root/"output")
                try:
                    for i in range(20):
                        reporter.submit({"speech":f"fixture {i}"})
                        reporter.queue.join()
                        self.assertIsNone(reporter.error)
                        self.assertEqual(len(list(reporter.job.path.glob("*.wav"))),1)
                    output=pathlib.Path(reporter.drain()["artifact_ref"])
                    self.assertTrue(output.exists())
                    self.assertEqual(len(list((root/"output").glob("*.wav"))),1)
                    self.assertEqual(reporter.drain()["artifact_ref"],str(output))
                finally:reporter.close()
                self.assertEqual(inspect_jobs(root/"jobs"),[])
                self.assertTrue(output.exists())
