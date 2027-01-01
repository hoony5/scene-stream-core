import json
import re
import sys
from time import monotonic
from urllib.error import HTTPError, URLError
from urllib.parse import quote
from urllib.request import HTTPRedirectHandler, Request, build_opener


class InvalidInput(ValueError):
    pass


class ServiceError(ValueError):
    pass


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, request, file, code, message, headers, new_url):
        return None


def unique_object(pairs):
    value = {}
    for key, child in pairs:
        if key in value:
            raise ValueError("duplicate JSON key")
        value[key] = child
    return value


def project_name(value):
    if type(value) is not str or not re.fullmatch(
        r"[A-Za-z0-9](?:[A-Za-z0-9._-]{0,98}[A-Za-z0-9])?", value
    ):
        raise InvalidInput
    return re.sub(r"[-_.]+", "-", value).lower()


def parse_input(value):
    if type(value) is not dict or set(value) != {"project", "version"}:
        raise InvalidInput
    project, version = project_name(value["project"]), value["version"]
    if type(version) is not str or not re.fullmatch(r"[0-9][A-Za-z0-9.!+_-]{0,63}", version):
        raise InvalidInput
    return project, version.lower()


def project_release(payload, project, version):
    info = payload["info"]
    if project_name(info["name"]) != project or info["version"].lower() != version:
        raise ServiceError
    requirement = info["requires_python"]
    if requirement is not None and (
        type(requirement) is not str or len(requirement) > 256
        or any(ord(ch) < 32 or ord(ch) > 126 for ch in requirement)
    ):
        raise ServiceError
    return {"project": project, "version": version, "requires_python": requirement}


def lookup(project, version):
    url = f"https://pypi.org/pypi/{quote(project, safe='')}/{quote(version, safe='')}/json"
    request = Request(url, headers={"Accept": "application/json"})
    limit = 2 * 1024 * 1024
    deadline = monotonic() + 3
    data = bytearray()
    with build_opener(NoRedirect()).open(request, timeout=3) as response:
        if response.status != 200 or response.headers.get_content_type() != "application/json":
            raise ServiceError
        while len(data) <= limit and monotonic() < deadline:
            chunk = response.read1(min(65536, limit + 1 - len(data)))
            if not chunk:
                payload = json.loads(data, object_pairs_hook=unique_object)
                return project_release(payload, project, version)
            data.extend(chunk)
    raise ServiceError


def main():
    if sys.argv[1:] != ["--fetch"]:
        print("service authorization required", file=sys.stderr)
        return 4
    try:
        raw = sys.stdin.buffer.read(1025)
        if len(raw) > 1024:
            raise InvalidInput
        project, version = parse_input(json.loads(raw, object_pairs_hook=unique_object))
    except (ValueError, RecursionError):
        print("invalid lookup input", file=sys.stderr)
        return 2
    try:
        result = lookup(project, version)
    except HTTPError as error:
        if error.code == 404:
            print("release not found", file=sys.stderr)
            return 3
        print("service error", file=sys.stderr)
        return 1
    except (URLError, OSError, ValueError, KeyError, TypeError, AttributeError, RecursionError):
        print("service error", file=sys.stderr)
        return 1
    print(json.dumps(result, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    sys.exit(main())
