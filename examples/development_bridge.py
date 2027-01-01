"""FS-104: approved Scene task -> actual local managed Host -> immutable sources."""
import hashlib
import json
import os
import pathlib
import subprocess
import tempfile
from development_intake import development_blueprint, encoded
from mission_runner import execute
from projection_binding import PinnedExecutable, unique_object


class ManagedDevelopment:
    def __init__(self, executable, sha256, config, root):
        self.pin = PinnedExecutable(executable, sha256)
        config = pathlib.Path(config)
        root = pathlib.Path(root)
        if not config.is_absolute() or config.is_symlink() or not root.is_absolute() or root.is_symlink():
            raise ValueError("absolute operator configuration and owned root required")
        self.config = config.resolve(strict=True)
        self.root = root.resolve(strict=True)
        marker = self.root / "scope.marker"
        if marker.is_symlink() or marker.stat().st_size>64 or marker.read_bytes() != b"scene-generation-v1\n":
            raise ValueError("generation scope marker required")
        self.config_pin = hashlib.sha256(self.config.read_bytes()).hexdigest()

    def operations(self, plan):
        development_blueprint(plan)
        return ["interface", "system", "feature"]

    def run_id(self, mission, blueprint):
        return "scene-" + hashlib.sha256(encoded([str(self.root), mission, blueprint])).hexdigest()[:32]

    def __call__(self, router, plan):
        self.operations(plan)
        result_summary = {}
        def handler(task, checkpoint):
            checkpoint()
            self.pin.verify_binary()
            if hashlib.sha256(self.config.read_bytes()).hexdigest() != self.config_pin:
                raise ValueError("operator config drift")
            blueprint = task["generation"]["blueprint"]
            run_id = self.run_id(plan["id"], blueprint)
            request = {"run": run_id, "blueprint": blueprint}
            base_mission = plan.get("refined_from")
            if (type(base_mission) is int and 0 < base_mission < plan["id"]
                and blueprint.get("domain") == "workflow"):
                base = dict(blueprint, transitions=blueprint["transitions"][:-1],
                            examples=blueprint["examples"][:-1])
                request["previous_run"] = self.run_id(base_mission, base)
            response = subprocess.run(
                [str(self.pin.executable), "--config", str(self.config), "agent-flow-local-development"],
                input=encoded(request),capture_output=True,timeout=120,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            if response.returncode or len(response.stdout) > 2_000_000:
                raise RuntimeError("managed development unavailable")
            data=json.loads(response.stdout,object_pairs_hook=unique_object)
            tasks=data.get("run",{}).get("tasks",{})
            stages=["interface","system","feature"]
            acks=[e["body"]["detail"]["task"] for e in data.get("journal",[]) if e["body"]["event"]=="ack"]
            if (data.get("schema")!="development.managed-result/v1" or data.get("completed") is not True
                or data.get("model_requests")!=0 or data["run"]["plan"]["run"]!=run_id
                or set(tasks)!=set(stages) or acks!=stages):
                raise ValueError("managed acceptance missing")
            artifacts=data["artifacts"]
            for stage in stages:
                st=tasks[stage]
                candidate=st["candidate"]
                if (st["phase"]!="accepted" or st["qa"]["passed"] is not True
                    or st["qa"]["candidate_sha256"]!=hashlib.sha256(candidate.encode()).hexdigest()
                    or json.loads(candidate,object_pairs_hook=unique_object)!=artifacts[stage]):
                    raise ValueError("managed candidate mismatch")
            checkpoint()  # stop before publication, not an unsafe claim of process abort
            language=artifacts["feature"]["language"]
            if not isinstance(language, str) or language != blueprint.get("language"):
                raise ValueError("unregistered source language")
            if blueprint.get("domain") == "workflow_ui":
                if language != "javascript" or artifacts["system"].get("entry") != "browser_html":
                    raise ValueError("unregistered workflow UI")
                name = "index.html"
            else:
                name = {"python":"app.py", "javascript":"app.cjs", "csharp":"Program.cs",
                        "postgresql":"schema.sql"}.get(language)
                if name is None:
                    raise ValueError("unregistered source language")
            files={"interface.json":encoded(artifacts["interface"]),"system.json":encoded(artifacts["system"]),
                   name:artifacts["feature"]["source"].encode(),
                   "receipt.json":encoded({"run":run_id,"acks":acks,"model_requests":0,"blueprint_sha256":data["blueprint_sha256"]})}
            dest=self.root/run_id
            def verify():
                return dest.is_dir() and not dest.is_symlink() and set(p.name for p in dest.iterdir())==set(files) and all(
                    not (dest/n).is_symlink() and (dest/n).is_file() and (dest/n).stat().st_size==len(b) and (dest/n).read_bytes()==b for n,b in files.items())
            if not dest.exists():
                with tempfile.TemporaryDirectory(prefix=".managed-",dir=self.root) as temp:
                    staging=pathlib.Path(temp)/"publish";staging.mkdir()
                    for n,b in files.items():
                        with (staging/n).open("xb") as f:f.write(b);f.flush();os.fsync(f.fileno())
                    checkpoint()
                    os.rename(staging,dest)
            if not verify():raise ValueError("published source mismatch")
            result_summary.update({"managed_run":run_id,"managed_stages":acks,"managed_model_requests":0})
            if data.get("workflow_runtime_validation") is not None:
                result_summary["workflow_runtime_validation"] = data["workflow_runtime_validation"]
            return {"kind":"source_changes","artifact_ref":str(dest),"verification_evidence":"Actual managed Host accepted interface/system/feature; runtime examples and invalid inputs checked"}
        result=execute(router,plan,{},task_handlers={1:handler},cooperative_tasks=(1,))
        return {**result,**result_summary}
