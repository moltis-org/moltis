"""The App Store Connect API, for the tools beside this file.

Reads ASC_KEY_ID, ASC_ISSUER_ID, and ASC_KEY_P8 (the .p8 file's text) as
testflight.sh does, and signs the API token with `openssl`, so it needs
nothing beyond the standard library.
"""

import base64
import http.client
import json
import os
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

API = "https://api.appstoreconnect.apple.com/v1"
MAX_PAGES = 10
RETRY_ATTEMPTS = 4
RETRY_DELAY = 5
MAX_RETRY_AFTER = 60
REQUEST_ERRORS = (
    urllib.error.URLError,
    TimeoutError,
    http.client.HTTPException,
    OSError,
)


def b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def raw_signature(der: bytes) -> bytes:
    """ES256 in a JWT is r and s as 32 bytes each; openssl writes the
    DER sequence of two integers."""
    if len(der) < 8 or der[0] != 0x30:
        raise ValueError("not a DER ECDSA signature")
    index = 2 if der[1] < 0x80 else 2 + (der[1] & 0x7F)
    parts = []
    for _ in range(2):
        if der[index] != 0x02:
            raise ValueError("not a DER ECDSA signature")
        length = der[index + 1]
        value = der[index + 2 : index + 2 + length].lstrip(b"\0")
        if len(value) > 32:
            raise ValueError("signature integer longer than 32 bytes")
        parts.append(value.rjust(32, b"\0"))
        index += 2 + length
    return parts[0] + parts[1]


def token(key_id: str, issuer: str, key_pem: str) -> str:
    now = int(time.time())
    header = b64url(json.dumps({"alg": "ES256", "kid": key_id, "typ": "JWT"}).encode())
    claims = b64url(
        json.dumps(
            {"iss": issuer, "iat": now, "exp": now + 600, "aud": "appstoreconnect-v1"}
        ).encode()
    )
    signing_input = f"{header}.{claims}".encode()
    with tempfile.TemporaryDirectory() as work:
        key_path = os.path.join(work, "key.p8")
        descriptor = os.open(key_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(descriptor, "w") as key_file:
            key_file.write(key_pem.strip() + "\n")
        der = subprocess.run(
            ["openssl", "dgst", "-sha256", "-sign", key_path],
            input=signing_input,
            capture_output=True,
            check=True,
        ).stdout
    return f"{header}.{claims}.{b64url(raw_signature(der))}"


def bearer_from_env() -> str:
    """A token good for ten minutes; raises KeyError naming a missing variable."""
    return token(
        os.environ["ASC_KEY_ID"], os.environ["ASC_ISSUER_ID"], os.environ["ASC_KEY_P8"]
    )


def _is_transient(error: BaseException) -> bool:
    if isinstance(error, urllib.error.HTTPError):
        return error.code == 429 or error.code >= 500
    return isinstance(error, REQUEST_ERRORS)


def _retry_delay(error: BaseException, attempt: int, base_delay: float) -> float:
    if isinstance(error, urllib.error.HTTPError) and error.headers is not None:
        retry_after = error.headers.get("Retry-After")
        if retry_after and retry_after.strip().isdigit():
            return min(int(retry_after.strip()), MAX_RETRY_AFTER)
    return base_delay * (2 ** (attempt - 1))


def _open_json(
    request: urllib.request.Request,
    *,
    allow_empty: bool = False,
    attempts: int = RETRY_ATTEMPTS,
    delay: float = RETRY_DELAY,
    sleep=None,
) -> dict:
    if attempts < 1:
        raise ValueError("attempts must be at least 1")
    wait_fn = time.sleep if sleep is None else sleep
    for attempt in range(1, attempts + 1):
        try:
            with urllib.request.urlopen(request, timeout=30) as response:
                payload = response.read()
            if allow_empty and not payload:
                return {}
            return json.loads(payload)
        except REQUEST_ERRORS as error:
            if attempt >= attempts or not _is_transient(error):
                raise
            wait = _retry_delay(error, attempt, delay)
            print(
                f"App Store Connect request failed (attempt {attempt} of {attempts}): "
                f"{error}; retrying in {wait}s",
                file=sys.stderr,
                flush=True,
            )
            wait_fn(wait)
    raise AssertionError("unreachable")


def get_url(url: str, bearer: str) -> dict:
    request = urllib.request.Request(url, headers={"Authorization": f"Bearer {bearer}"})
    return _open_json(request)


def get(path: str, query: dict, bearer: str) -> dict:
    url = f"{API}/{path}?{urllib.parse.urlencode(query)}"
    return get_url(url, bearer)


def get_all(path: str, query: dict, bearer: str) -> list:
    """Fetch every page, following only links back to this API."""
    url = f"{API}/{path}?{urllib.parse.urlencode(query)}"
    resources = []
    for _ in range(MAX_PAGES):
        response = get_url(url, bearer)
        resources.extend(response["data"])
        url = response.get("links", {}).get("next")
        if not url:
            return resources
        parsed = urllib.parse.urlsplit(url)
        if (
            parsed.scheme != "https"
            or parsed.netloc != "api.appstoreconnect.apple.com"
            or not parsed.path.startswith("/v1/")
        ):
            raise ValueError("App Store Connect returned an unsafe pagination URL")
    raise RuntimeError(f"App Store Connect returned more than {MAX_PAGES} pages")


def send(
    method: str,
    path: str,
    body: dict,
    bearer: str,
    *,
    attempts: int = RETRY_ATTEMPTS,
) -> dict:
    request = urllib.request.Request(
        f"{API}/{path}",
        data=json.dumps(body).encode(),
        method=method,
        headers={"Authorization": f"Bearer {bearer}", "Content-Type": "application/json"},
    )
    return _open_json(request, allow_empty=True, attempts=attempts)


def app_id(bundle_id: str, bearer: str):
    """The app's App Store Connect ID, or None when it has no such app."""
    apps = get("apps", {"filter[bundleId]": bundle_id, "fields[apps]": "bundleId"}, bearer)
    return next(
        (item["id"] for item in apps["data"] if item["attributes"]["bundleId"] == bundle_id),
        None,
    )
