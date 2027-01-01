"""FS-40 small boundary checks; native and semantic integration are measured separately."""
import pathlib
import sys
import tempfile
import unittest
import wave
sys.path.insert(0,str(pathlib.Path(__file__).resolve().parents[1]/"examples"))
from voice_stream import speech_text,wav_chunks

class VoiceStreamContract(unittest.TestCase):
    def test_only_word_final_commas(self):
        self.assertEqual(speech_text("유튜브, 열어줘"),"유튜브 열어줘")
        self.assertEqual(speech_text("show scene status,"),"show scene status")
        for text in ("object 1,000", "show node 42, delete node 42", "show scene status; delete", "foo,bar"):
            self.assertEqual(speech_text(text),text)
        self.assertEqual(speech_text("유튜브, 열지 마"),"유튜브 열지 마")
    def test_truncated_wav_is_not_an_endpoint(self):
        with tempfile.TemporaryDirectory() as d:
            path=pathlib.Path(d)/"a.wav"
            with wave.open(str(path),"wb") as w:
                w.setparams((1,2,16000,0,"NONE",""));w.writeframes(bytes(640))
            self.assertEqual(sum(map(len,wav_chunks(path))),640)
            path.write_bytes(path.read_bytes()[:-2])
            with self.assertRaises(ValueError):list(wav_chunks(path))
    def test_native_player_capture_handoff(self):
        import concurrent.futures, os, subprocess, time
        from voice_stream import Router
        from owned_playback import OwnedPlayback
        if os.environ.get("SCENE_STREAM_NATIVE_PLAYBACK_TEST")!="1":
            self.skipTest("opt-in actual native player test; silent PCM only")
        if sys.platform not in ("darwin","win32"):self.skipTest("no supported native player")
        root=pathlib.Path(__file__).resolve().parents[1]
        binary=root/"target"/"release"/("scene-stream.exe" if os.name=="nt" else "scene-stream")
        if not binary.is_file():self.fail("build release engine first")
        with tempfile.TemporaryDirectory() as d:
            work=pathlib.Path(d);lex=work/"lex.db";path=work/"silence.wav"
            subprocess.run([str(binary),"lexicon","seed",str(lex)],check=True,stdout=subprocess.DEVNULL)
            with wave.open(str(path),"wb") as w:
                w.setparams((1,2,16000,0,"NONE",""));w.writeframes(bytes(16000*2*3))
            r=Router(str(binary),str(lex),str(work/"profile.db"),mission=True)
            player=OwnedPlayback()
            try:
                with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                    f=pool.submit(player.play,r,path)
                    deadline=time.monotonic()+5
                    while player.active_token() is None and time.monotonic()<deadline:time.sleep(.005)
                    token=player.active_token();self.assertIsNotNone(token)
                    with self.assertRaises(RuntimeError):r.event(op="capture_begin",token=1)
                    gate=player.begin_capture(r,2)
                    self.assertTrue(gate["capturing"])
                    self.assertFalse(f.result(5))
                    self.assertFalse(player.interrupt(token))
                    self.assertIsNone(player.play(r,path))
                    with self.assertRaises(RuntimeError):player.begin_capture(r,3)
                    r.event(op="capture_end",token=2)
                    self.assertTrue(player.begin_capture(r,3)["capturing"])
                    r.event(op="capture_end",token=3)
            finally:r.close()

if __name__=="__main__":unittest.main()
