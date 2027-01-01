"""The native development plan boundary used by both execution modes."""
import json

from mission_runner import capability


def encoded(v):
    return json.dumps(v, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def development_blueprint(plan):
    tasks = plan.get("tasks", [])
    if (plan.get("state") != "planned" or plan.get("execution") != "unbound"
        or plan.get("constraints", {}).get("no_deploy") is not True or len(tasks) != 1):
        raise ValueError("single finalized managed development task required")
    task = tasks[0]
    blueprint = task.get("generation", {}).get("blueprint")
    if not isinstance(blueprint, dict) or len(encoded(blueprint)) > 4096:
        raise ValueError("managed blueprint bound")
    domain = blueprint.get("domain")
    if domain is not None and not isinstance(domain, str):
        raise ValueError("invalid development domain")
    target = {
        "records": "record_program", "workflow": "workflow_program",
        "grid_game": "grid_game", "package_release": "package_release",
        "rest_api": "rest_api", "postgres_database": "postgres_database",
        "workflow_ui": "workflow_ui",
    }.get(domain, "metric_program")
    if (capability(task) != ("develop", "code_editor", "managed_development", "create", target, "source_changes")
        or task["id"] != 1 or task["lane"] != "execute" or task["depends_on"] or task.get("guard")
        or task.get("generation", {}).get("op") != "develop"):
        raise ValueError("unregistered managed development capability")
    return blueprint
