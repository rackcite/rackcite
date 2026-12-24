"""Stdlib-only Python client for the RackCite API.

Free endpoints: catalog, preview, replay, fixing, fixing_history, live_feed.
Paid endpoint: quote_challenge() calls GET /api/quote without a payment header
and returns the parsed HTTP 402 x402 challenge. Paying is intentionally left
to an x402 payment client of your choice; retry GET /api/quote with a
PAYMENT-SIGNATURE header after signing the challenge.

No third-party dependencies: uses urllib.request from the standard library.
"""

from __future__ import annotations

import base64
import json
import urllib.error
import urllib.parse
import urllib.request
from typing import Any, Dict, Optional

DEFAULT_BASE_URL = "https://rackcite.sieralabs.com"
__version__ = "0.1.0"


class RackCiteError(Exception):
    """Raised for non-2xx responses other than the expected 402 challenge."""

    def __init__(self, message: str, status: int, body: Any = None) -> None:
        super().__init__(message)
        self.status = status
        self.body = body


def _origin(url: str):
    parts = urllib.parse.urlsplit(url)
    scheme = parts.scheme.lower()
    host = (parts.hostname or "").lower()
    port = parts.port
    if port is None:
        port = {"http": 80, "https": 443}.get(scheme)
    return (scheme, host, port)


class _OriginAwareRedirectHandler(urllib.request.HTTPRedirectHandler):
    """Strip credentials on cross-origin redirects and block HTTPS downgrades."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        newurl = urllib.parse.urljoin(req.full_url, newurl)
        old_scheme = urllib.parse.urlsplit(req.full_url).scheme.lower()
        new_scheme = urllib.parse.urlsplit(newurl).scheme.lower()
        if old_scheme == "https" and new_scheme == "http":
            raise urllib.error.HTTPError(
                newurl, code, "refusing redirect from HTTPS to HTTP", headers, fp
            )
        new_req = super().redirect_request(req, fp, code, msg, headers, newurl)
        if new_req is None:
            return None
        if _origin(req.full_url) != _origin(newurl):
            for header_store in (new_req.headers, new_req.unredirected_hdrs):
                for key in list(header_store):
                    if key.lower() in ("x-api-key", "authorization"):
                        header_store.pop(key, None)
        return new_req


class RackCiteClient:
    def __init__(
        self,
        base_url: str = DEFAULT_BASE_URL,
        api_key: Optional[str] = None,
        timeout: float = 15.0,
        opener: Any = None,
    ) -> None:
        self.base_url = base_url.rstrip("/")
        self.api_key = api_key
        self.timeout = timeout
        if opener is not None:
            self._opener = opener
        else:
            self._opener = urllib.request.build_opener(
                _OriginAwareRedirectHandler()
            ).open

    def _headers(self, extra: Optional[Dict[str, str]] = None) -> Dict[str, str]:
        headers = {"Accept": "application/json", "User-Agent": "rackcite-python-client/0.1.0"}
        if self.api_key:
            headers["X-API-Key"] = self.api_key
        if extra:
            headers.update(extra)
        return headers

    @staticmethod
    def _query(params: Dict[str, Any]) -> str:
        clean = {k: v for k, v in params.items() if v is not None and v != ""}
        return ("?" + urllib.parse.urlencode(clean)) if clean else ""

    def _request(self, path: str, params: Optional[Dict[str, Any]] = None,
                 method: str = "GET", body: Optional[Dict[str, Any]] = None) -> Any:
        url = f"{self.base_url}{path}{self._query(params or {})}"
        data = None
        headers = self._headers()
        if body is not None:
            data = json.dumps(body).encode("utf-8")
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with self._opener(req, timeout=self.timeout) as resp:
                raw = resp.read().decode("utf-8")
                return json.loads(raw) if raw else None
        except urllib.error.HTTPError as err:
            raw = ""
            try:
                raw = err.read().decode("utf-8")
            except Exception:
                pass
            parsed: Any = None
            try:
                parsed = json.loads(raw) if raw else None
            except ValueError:
                parsed = raw
            message = (
                parsed.get("message") if isinstance(parsed, dict) else None
            ) or f"RackCite request failed with HTTP {err.code}"
            raise RackCiteError(message, err.code, parsed) from None

    def catalog(self) -> Dict[str, Any]:
        """GET /api/catalog — full catalog (39 models / 50 variants)."""
        return self._request("/api/catalog")

    def preview(self, gpu: Optional[str] = None, variant: Optional[str] = None,
                hours: Optional[int] = None, billing: Optional[str] = None) -> Dict[str, Any]:
        """GET /api/preview — free limited real cheapest comparable verdict."""
        return self._request("/api/preview", {
            "gpu": gpu, "variant": variant, "hours": hours, "billing": billing,
        })

    def replay(self) -> Dict[str, Any]:
        """GET /api/replay — free deterministic example with passages and hashes."""
        return self._request("/api/replay")

    def fixing(self) -> Dict[str, Any]:
        """GET /api/fixing — latest fixing snapshot + chain verification."""
        return self._request("/api/fixing")

    def fixing_history(self, limit: Optional[int] = None) -> Dict[str, Any]:
        """GET /api/fixing/history?limit= — dated fixing entries."""
        return self._request("/api/fixing/history", {"limit": limit})

    def live_feed(self) -> Dict[str, Any]:
        """GET /api/live/feed — real live market board feed (poll every 15s)."""
        return self._request("/api/live/feed")

    def quote_challenge(self, gpu: Optional[str] = None, variant: Optional[str] = None,
                        hours: Optional[int] = None, billing: Optional[str] = None) -> Dict[str, Any]:
        """Call GET /api/quote unpaid and return the parsed x402 HTTP 402 challenge.

        The returned dict contains the JSON challenge body plus
        ``paymentRequiredHeader`` (raw base64) and ``paymentRequired`` (decoded).
        Hand it to an x402 payment client, then retry GET /api/quote with a
        PAYMENT-SIGNATURE header.
        """
        url = f"{self.base_url}/api/quote" + self._query({
            "gpu": gpu, "variant": variant, "hours": hours, "billing": billing,
        })
        req = urllib.request.Request(url, headers=self._headers(), method="GET")
        try:
            with self._opener(req, timeout=self.timeout) as resp:
                raw = resp.read().decode("utf-8")
                parsed = json.loads(raw) if raw else None
                raise RackCiteError(
                    "Expected 402 challenge but the request succeeded", resp.status, parsed
                )
        except urllib.error.HTTPError as err:
            raw = ""
            try:
                raw = err.read().decode("utf-8")
            except Exception:
                pass
            try:
                body = json.loads(raw) if raw else {}
            except ValueError:
                body = {}
            if err.code != 402:
                message = body.get("message") if isinstance(body, dict) else None
                raise RackCiteError(
                    message or f"Expected 402 challenge, got HTTP {err.code}",
                    err.code, body,
                ) from None
            header = None
            try:
                header = err.headers.get("PAYMENT-REQUIRED")
            except Exception:
                header = None
            decoded = None
            if header:
                try:
                    decoded = json.loads(base64.b64decode(header).decode("utf-8"))
                except Exception:
                    decoded = None
            result = dict(body) if isinstance(body, dict) else {"body": body}
            result["paymentRequiredHeader"] = header
            result["paymentRequired"] = decoded
            return result

    def mcp(self, method: str, params: Optional[Dict[str, Any]] = None) -> Dict[str, Any]:
        """POST /mcp JSON-RPC 2.0 call (tools/list, tools/call, initialize)."""
        payload: Dict[str, Any] = {"jsonrpc": "2.0", "id": 1, "method": method}
        if params is not None:
            payload["params"] = params
        return self._request("/mcp", method="POST", body=payload)
