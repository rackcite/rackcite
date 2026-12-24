import io
import json
import unittest
import urllib.error
from unittest import mock

from rackcite_client import (
    RackCiteClient,
    RackCiteError,
    _OriginAwareRedirectHandler,
)


class FakeResponse:
    def __init__(self, payload, status=200, headers=None):
        self._raw = json.dumps(payload).encode("utf-8")
        self.status = status
        self.headers = headers or {}

    def read(self):
        return self._raw

    def __enter__(self):
        return self

    def __exit__(self, *args):
        return False


def http_error(url, code, payload, headers=None):
    return urllib.error.HTTPError(
        url, code, "error", headers or {}, io.BytesIO(json.dumps(payload).encode("utf-8"))
    )


class RackCiteClientTests(unittest.TestCase):
    def test_catalog_and_preview_build_requests_and_auth_header(self):
        calls = []

        def fake_urlopen(req, timeout=15.0):
            calls.append((req, timeout))
            if req.full_url.endswith("/api/catalog"):
                return FakeResponse({"gpus": [], "count": 0, "variantCount": 0, "notes": ""})
            return FakeResponse({"limited": True, "verdict": {"cheapestProvider": "X"}})

        client = RackCiteClient(base_url="https://example.test/", api_key="rc_live_demo", opener=fake_urlopen)
        self.assertEqual(client.catalog()["count"], 0)
        preview = client.preview(gpu="H100", variant="SXM", hours=168)
        self.assertTrue(preview["limited"])

        self.assertEqual(calls[0][0].full_url, "https://example.test/api/catalog")
        self.assertEqual(calls[1][0].full_url,
                         "https://example.test/api/preview?gpu=H100&variant=SXM&hours=168")
        self.assertEqual(calls[0][0].get_header("X-api-key"), "rc_live_demo")
        self.assertEqual(calls[0][1], 15.0)

    def test_fixing_live_and_replay(self):
        def fake_urlopen(req, timeout=15.0):
            if "/api/fixing/history" in req.full_url:
                self.assertTrue(req.full_url.endswith("?limit=5"))
                return FakeResponse({"fixings": [], "count": 0})
            return FakeResponse({"ok": True})

        client = RackCiteClient(base_url="https://example.test", opener=fake_urlopen)
        self.assertEqual(client.fixing_history(limit=5)["count"], 0)
        self.assertEqual(client.fixing()["ok"], True)
        self.assertEqual(client.live_feed()["ok"], True)
        self.assertEqual(client.replay()["ok"], True)

    def test_error_raises_with_status_and_message(self):
        def fake_urlopen(req, timeout=15.0):
            raise http_error(req.full_url, 400, {"error": "invalid_parameters", "message": "bad gpu"})

        client = RackCiteClient(base_url="https://example.test", opener=fake_urlopen)
        with self.assertRaises(RackCiteError) as ctx:
            client.preview(gpu="NOPE")
        self.assertEqual(ctx.exception.status, 400)
        self.assertEqual(str(ctx.exception), "bad gpu")

    def test_quote_challenge_parses_402_header(self):
        challenge = {"x402Version": 2, "resource": {"url": "x"}, "accepts": [{"amount": "20000"}]}
        import base64
        header = base64.b64encode(json.dumps(challenge).encode()).decode()

        def fake_urlopen(req, timeout=15.0):
            self.assertIn("/api/quote?", req.full_url)
            raise http_error(req.full_url, 402, challenge, headers={"PAYMENT-REQUIRED": header})

        client = RackCiteClient(base_url="https://example.test", opener=fake_urlopen)
        out = client.quote_challenge(gpu="H100", variant="SXM", hours=168)
        self.assertEqual(out["x402Version"], 2)
        self.assertEqual(out["accepts"][0]["amount"], "20000")
        self.assertEqual(out["paymentRequiredHeader"], header)
        self.assertEqual(out["paymentRequired"]["x402Version"], 2)

    def test_quote_challenge_unexpected_status_raises(self):
        def fake_urlopen(req, timeout=15.0):
            raise http_error(req.full_url, 401, {"error": "invalid_api_key", "message": "Invalid key"})

        client = RackCiteClient(base_url="https://example.test", opener=fake_urlopen)
        with self.assertRaises(RackCiteError) as ctx:
            client.quote_challenge(gpu="H100")
        self.assertEqual(ctx.exception.status, 401)

    def test_redirect_handler_preserves_same_origin_credentials(self):
        handler = _OriginAwareRedirectHandler()
        req = urllib.request.Request(
            "https://example.test/api/catalog",
            headers={"X-API-Key": "rc_live_demo", "Authorization": "Bearer secret"},
        )
        redirected = handler.redirect_request(
            req, None, 302, "Found", {}, "https://example.test/api/fixing"
        )
        self.assertEqual(redirected.full_url, "https://example.test/api/fixing")
        self.assertEqual(redirected.get_header("X-api-key"), "rc_live_demo")
        self.assertEqual(redirected.get_header("Authorization"), "Bearer secret")

    def test_redirect_handler_strips_credentials_on_cross_origin(self):
        handler = _OriginAwareRedirectHandler()
        for target in (
            "https://other.test/api/catalog",
            "https://example.test:8443/api/catalog",
            "http://example.test/api/catalog",
        ):
            req = urllib.request.Request(
                "https://example.test/api/catalog",
                headers={
                    "X-API-Key": "rc_live_demo",
                    "Authorization": "Bearer secret",
                    "Accept": "application/json",
                },
            )
            if target.startswith("http://"):
                with self.assertRaises(urllib.error.HTTPError):
                    handler.redirect_request(req, None, 302, "Found", {}, target)
                continue
            redirected = handler.redirect_request(req, None, 302, "Found", {}, target)
            self.assertEqual(redirected.full_url, target)
            self.assertIsNone(redirected.get_header("X-api-key"))
            self.assertIsNone(redirected.get_header("Authorization"))
            self.assertEqual(redirected.get_header("Accept"), "application/json")

    def test_redirect_handler_rejects_https_to_http(self):
        handler = _OriginAwareRedirectHandler()
        req = urllib.request.Request("https://example.test/api/catalog")
        with self.assertRaises(urllib.error.HTTPError):
            handler.redirect_request(
                req, None, 302, "Found", {}, "http://example.test/api/catalog"
            )

    def test_mcp_posts_jsonrpc(self):
        seen = {}

        def fake_urlopen(req, timeout=15.0):
            seen["method"] = req.get_method()
            seen["body"] = json.loads(req.data.decode())
            return FakeResponse({"jsonrpc": "2.0", "id": 1, "result": {"tools": []}})

        client = RackCiteClient(base_url="https://example.test", opener=fake_urlopen)
        out = client.mcp("tools/list")
        self.assertEqual(out["result"]["tools"], [])
        self.assertEqual(seen["method"], "POST")
        self.assertEqual(seen["body"]["method"], "tools/list")


if __name__ == "__main__":
    unittest.main()
