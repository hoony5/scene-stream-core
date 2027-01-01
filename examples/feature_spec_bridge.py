"""FS-103: product-specific candidate authoring for the existing ontology owner.

The native CLI validates the shared catalog; this adapter only supplies the
closed checklist domain's declarations. No new ontology or execution owner.
"""
import ast
import hashlib
import json
import os
import pathlib
import tempfile
from html.parser import HTMLParser

from ontology_bridge import canonical, digest
from projection_binding import unique_object

FEATURES = frozenset(("search", "sort", "filter"))
ANCHOR = "FEAT-CHECKLIST"
NS = "scene.checklist"
SLICE = "local-development"


def checked_file(path, sha, limit=262144):
    path = pathlib.Path(path)
    if not path.is_absolute() or path.is_symlink() or not path.is_file() or not 0 < path.stat().st_size <= limit:
        raise ValueError("absolute bounded pinned source required")
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != sha:
        raise ValueError("source pin drift")
    return raw


def candidate(features, revision, library, source_sha):
    """Project declaration from the typed requirement, never from generated output."""
    if not isinstance(features, (set, frozenset)) or not features <= FEATURES or type(revision) is not int or not 1 <= revision <= 32:
        raise ValueError("unregistered feature selection")
    enabled = ", ".join(sorted(features)) or "none"
    records, relations = [], []

    def record(rid, kind, label, props, changed=False, owner="M-CHECKLIST"):
        row = dict(namespace=NS, id=rid, guid=None, kind=kind, moduleRef=owner,
                   label=label, description=label, revision=revision if changed else 1,
                   lifecycle="active", provenance="DECLARED_SEMANTICS", sourceRefs=[], properties=props)
        row["digest"] = digest(row)
        records.append(row)

    def edge(a, pred, b):
        row = dict(from_={"id":a,"property":None}, to={"id":b,"property":None}, predicate=pred, qualifier="")
        row["from"] = row.pop("from_")
        row["id"] = "AO-REL-" + digest({**row,"namespace":NS})[:32]
        row.update(provenance="DECLARED_SEMANTICS",sourceRefs=[])
        relations.append(row)

    record("M-CHECKLIST","module","Local checklist generator",
           dict(rootLocator="src",layer="domain",publicSurface=["JSON feature delta"],boundaryChecks=["FS-100"],owner="Scene Stream Rust engine"),owner=None)
    record("REQ-CHECKLIST","requirement","Checklist capability selection",
           dict(intent="Create or revise a local checklist",expectedOutcome="Enabled capabilities: "+enabled,priority="P0",nonGoals="No hosting, accounts, persistence migration or arbitrary framework generation"),True)
    record(ANCHOR,"feature","Checklist",dict(responsibility="Local checklist",behavior="Enable only: "+enabled,requirementRefs=["REQ-CHECKLIST"]),True)
    record("UC-CHECKLIST","use_case","Generate local revision",dict(trigger="Finalized typed delta",precondition="Approved root and current revision",result="Immutable HTML and JSON CLI artifacts",failure="Reject invalid input or drift; do not overwrite"))
    record("CTR-CHECKLIST","contract","Checklist artifact and item contract",dict(version="FS-100",authority="Rust generator and normative specification",compatibility="items with text and done; optional query, sort and filter according to selected features",failure="Disabled CLI operation rejects; no network"))
    record("INV-CHECKLIST","invariant","Immutable revision",dict(condition="Existing revisions are not overwritten",onViolation="Reject and preserve evidence",scope="Local generation"))
    record("TX-CHECKLIST","transaction","Revision publication",dict(boundary="One generation root",isolation="Exclusive generation lease",receipt="Immutable revision directory",rollback="Do not overwrite previous revision; preserve failed evidence"))
    record("PAGE-CHECKLIST","page","Local checklist page",dict(route="/index.html",viewModelRef=None,layoutRef="LAYOUT-CHECKLIST",states=["empty","items"],qaId="checklist"))
    record("LAYOUT-CHECKLIST","layout_policy","Responsive layout",dict(referenceWidth=None,scaleMode="adaptive",scaleProperties=[],spacingRefs=[],constraint="Single bounded content column",aspectPolicy="Natural content",overflowPolicy="Normal document scroll",minHitTarget=None))
    record("STATE-CHECKLIST","state_model","Checklist item state",dict(states=["open","done"],initial="open",terminal=[],transitionAuthority="Local checkbox interaction"))
    for state,condition,effect in (("open","Checkbox is clear","Item available"),("done","Checkbox is checked","Item completed")):
        record("ENUM-"+state,"enum_member",state,dict(ownerRef="STATE-CHECKLIST",wireValue=state,appliesWhen=condition,effect=effect))
    for a,b in (("open","done"),("done","open")):
        record("TRANS-"+b,"transition","Toggle "+b,dict(stateModelRef="STATE-CHECKLIST",fromState=a,toState=b,guard="User toggles checkbox",effect="Set done flag and render"))
    record("DECISION-CHECKLIST","decision","Local only",dict(question="Where does generation run?",rationale="Explicit owned local root",alternatives=["remote deployment excluded"],status="accepted",reopenCondition="Operator changes scope"))
    record("AC-CHECKLIST","acceptance","Selected features and immutable output",dict(priority="P0",condition="Known typed delta and generated revision",action="Inspect HTML controls, Python AST and run independent CLI cases",expected="Enabled capabilities: "+enabled+"; disabled options rejected",failure="Any missing/extra capability or failing case",dueStage="implementation_review"),True)
    record("SRC-CHECKLIST","source","Normative generation contract",dict(path="formal/SPEC.md",symbol="FS-100",contentSha256=source_sha,sourceRole="canonical"))
    for a,p,b in ((ANCHOR,"satisfies","REQ-CHECKLIST"),(ANCHOR,"contains","UC-CHECKLIST"),(ANCHOR,"contains","PAGE-CHECKLIST"),(ANCHOR,"produces","CTR-CHECKLIST"),("UC-CHECKLIST","invokes","TX-CHECKLIST"),("PAGE-CHECKLIST","binds_state","STATE-CHECKLIST"),(ANCHOR,"governed_by","INV-CHECKLIST"),(ANCHOR,"governed_by","DECISION-CHECKLIST"),(ANCHOR,"verified_by","AC-CHECKLIST"),("AC-CHECKLIST","supported_by","SRC-CHECKLIST")):
        edge(a,p,b)
    snapshot=dict(schema="agent-ontology.snapshot.v0.2",catalogDigest=library["catalogDigest"],namespace=NS,slice=SLICE,
                  revision=revision,records=sorted(records,key=lambda r:r["id"]),relations=sorted(relations,key=lambda r:r["id"]),retiredIds=[])
    snapshot["digest"]=digest(snapshot)
    refs={
        "AO-AS-ANCHOR":["REQ-CHECKLIST","PAGE-CHECKLIST","LAYOUT-CHECKLIST","STATE-CHECKLIST","ENUM-open","ENUM-done","TRANS-open","TRANS-done"],
        "AO-AS-BOUNDARY":["M-CHECKLIST"],
        "AO-AS-RESPONSIBILITY":[ANCHOR,"UC-CHECKLIST"],
        "AO-AS-CONTRACT":["CTR-CHECKLIST"],
        "AO-AS-CONDITION":["INV-CHECKLIST","DECISION-CHECKLIST"],
        "AO-AS-FAILURE":["TX-CHECKLIST"],
        "AO-AS-AC":["AC-CHECKLIST"],
        "AO-AS-SOURCE":["SRC-CHECKLIST"],
        "AO-AS-RELATION":[],
    }
    bindings, placements = [], []
    tmpl=next(v for v in library["templates"] if v["id"]=="AO-TPL-SYSTEM")
    ep=[{"id":r["id"],"digest":digest(r)} for r in snapshot["relations"]]
    for placement in tmpl["slots"]:
        slot=placement["slotRef"]
        bid="B-"+slot if slot in refs else None
        if bid:
            bindings.append(dict(id=bid,slotRef=slot,state="PINNED_REFERENCE",recordIds=refs[slot],
                                 relationIds=[r["id"] for r in ep] if slot=="AO-AS-RELATION" else [],reason=None))
        placements.append(dict(id=placement["id"],bindingId=bid,applicability="TRUE" if bid else "FALSE",
                               applicabilityReason="Selected local checklist declaration" if bid else "No separate external resource or generation contract"))
    author=dict(schema="agent-ontology.authoring-selection.v1",id="FS103-CHECKLIST",fixture=False,
                templateLibraryDigest=digest(library),projectRef="scene-checklist",
                snapshot={k:snapshot[k] for k in ("namespace","slice","digest","catalogDigest")},role="author",
                goal="Review exact selected local checklist capabilities",
                scope={"include":[ANCHOR],"exclude":[],"reviewOnly":[r["id"] for r in snapshot["records"] if r["id"]!=ANCHOR]},
                constraints=[],sources=[dict(id="SOURCE-SPEC",kind="source",locator="formal/SPEC.md",sha256=source_sha,authority="Normative FS-100 contract")],
                recordPins=[{k:r[k] for k in ("id","revision","digest")} for r in snapshot["records"]],relationPins=ep,
                bindings=bindings,views=[dict(templateId=tmpl["id"],targetIds=[ANCHOR],placements=placements)],
                acceptance=dict(requiredCheckIds=["AC-CHECKLIST"],independentResult="NOT_RUN"),status="REVIEW_CANDIDATE",unresolved=[],
                actualExecutionVerified=False,productAcceptanceVerified=False,executionAuthorized=False)
    # Lenses use existing slot bindings. Explicit non-applicability is limited
    # to components not present in this closed offline implementation.
    axes=[
        ("intent",["ANCHOR"],"Selected features"),
        ("function",["RESPONSIBILITY"],"Checklist generation"),
        ("view",["ANCHOR"],"Local HTML page and layout"),
        ("viewModel",[],"Direct DOM controller; no dedicated view model"),
        ("model",["CONTRACT"],"Item wire contract"),
        ("core",["BOUNDARY","RESPONSIBILITY","CONDITION","FAILURE"],"Native generator, invariant and publication"),
        ("infrastructure",[],"No service, deploy, remote environment or backup service"),
        ("data",[],"No persistent DB or separate declared data-flow component; item shape is in model and interface"),
        ("interface",["CONTRACT"],"JSON CLI and artifact contract"),
        ("state",["ANCHOR"],"Local checkbox item state"),
        ("policy",["CONDITION"],"Explicit local-only decision"),
        ("assurance",["AC"],"Independent checklist acceptance"),
    ]
    request=dict(schema="agent-ontology.feature-spec-request.v1",featureId=ANCHOR,authoring=author,axes=[
        dict(id=id,applicability="TRUE" if slots else "FALSE",bindingIds=["B-AO-AS-"+s for s in slots],reason=why)
        for id,slots,why in axes])
    return snapshot, request


class FeatureReview:
    def __init__(self, ontology, template, template_sha, source, source_sha):
        self.ontology=ontology
        self.template=pathlib.Path(template)
        self.template_sha=template_sha
        self.source=pathlib.Path(source)
        self.source_sha=source_sha
        self.library=json.loads(checked_file(self.template,template_sha),object_pairs_hook=unique_object)
        checked_file(self.source,source_sha)

    def review(self, features, revision):
        checked_file(self.template,self.template_sha)
        checked_file(self.source,self.source_sha)
        snapshot,request=candidate(features,revision,self.library,self.source_sha)
        self.ontology.verify_scratch()
        with tempfile.TemporaryDirectory(prefix="feature-",dir=self.ontology.scratch) as name:
            paths=[]
            for key,body in (("snapshot",snapshot),("request",request)):
                p=pathlib.Path(name)/(key+".json")
                fd=os.open(p,os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600)
                with os.fdopen(fd,"wb") as stream:stream.write(canonical(body))
                paths.append(str(p))
            rc,value=self.ontology.invoke(["context","--view","feature-spec","--snapshot",paths[0],"--template",str(self.template),
                  "--request",paths[1],"--request-digest",digest(request),"--role","author","--targets",ANCHOR],max_bytes=262144,review=True)
        if value.get("schema")!="agent-ontology.feature-spec-review.v1" or value.get("requestDigest")!=digest(request) or value.get("snapshotDigest")!=snapshot["digest"] or value.get("featureId")!=ANCHOR or value.get("catalogDigest")!=self.library["catalogDigest"] or any(value.get(k) is not False for k in ("semanticCompletenessVerified","actualExecutionVerified","productAcceptanceVerified","executionAuthorized")):
            raise ValueError("feature spec response identity or authority")
        status=value.get("status")
        if status!="FEATURE_SPEC_REFERENCE_READY" or rc!=0:
            raise ValueError("feature spec HOLD")
        if {a["id"]:a["status"] for a in value["axes"]}!={a["id"]:"PINNED_REFERENCES_READY" if a["applicability"]=="TRUE" else "NOT_APPLICABLE" for a in request["axes"]}:
            raise ValueError("feature coverage mismatch")
        return {"status":"reference_ready","review_sha256":digest(value)}


class Controls(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids=[]
    def handle_starttag(self,tag,attrs):
        self.ids.extend(v for k,v in attrs if k=="id")


def verify_artifacts(root, expected, reference=None):
    """Product source observation, not whole-program semantic proof."""
    raw={}
    for name in ("app.py","index.html"):
        file=root/name
        if file.is_symlink() or not file.is_file() or not 0<file.stat().st_size<=32768:
            raise ValueError("artifact source bound")
        raw[name]=file.read_bytes()
    tree=ast.parse(raw["app.py"])
    assigns=[n for n in tree.body if isinstance(n,ast.Assign) and any(isinstance(t,ast.Name) and t.id=="FEATURES" for t in n.targets)]
    if len(assigns)!=1:
        raise ValueError("feature declaration AST binding")
    value=ast.literal_eval(assigns[0].value)
    if not isinstance(value,(set,dict)) or (isinstance(value,dict) and value) or set(value)!=expected:
        raise ValueError("Python feature declaration mismatch")
    controls=Controls()
    controls.feed(raw["index.html"].decode("utf-8"))
    if len(controls.ids)!=len(set(controls.ids)) or set(controls.ids)&FEATURES!=expected or not {"add","item","items"}<=set(controls.ids):
        raise ValueError("HTML control binding mismatch")
    return {"schema":"scene-stream.feature-source-observation.v1",
            "feature_id":ANCHOR,"review_sha256":reference["review_sha256"] if reference else None,
            "artifact_sha256":{name:hashlib.sha256(data).hexdigest() for name,data in raw.items()},
            "python_assignment":{"file":"app.py","symbol":"FEATURES","line":assigns[0].lineno,"observed_features":sorted(value)},
            "html_control_ids":sorted(set(controls.ids)&FEATURES),
            "semantic_completeness_verified":False,"execution_authorized":False}
