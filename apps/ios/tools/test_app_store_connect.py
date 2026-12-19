#!/usr/bin/env python3
"""Tests App Store Connect response handling with the standard library."""

import http.client
import io
import json
import unittest
import unittest.mock
import urllib.error

import app_store_connect as asc

mock = unittest.mock


def http_error(code, headers=None):
    return urllib.error.HTTPError(
        "https://api.appstoreconnect.apple.com/v1/builds",
        code,
        "error",
        headers or {},
        io.BytesIO(b"{}"),
    )


class Response:
    def __init__(self, body):
        self.body = body

    def __enter__(self):
        return self

    def __exit__(self, *_):
        return False

    def read(self):
        return self.body


class SendTests(unittest.TestCase):
    @mock.patch("app_store_connect.urllib.request.urlopen")
    def test_empty_success_response_is_accepted(self, urlopen):
        urlopen.return_value = Response(b"")

        result = asc.send("POST", "builds/b/relationships/betaGroups", {}, "token")

        self.assertEqual(result, {})

    @mock.patch("app_store_connect.urllib.request.urlopen")
    def test_json_success_response_is_decoded(self, urlopen):
        expected = {"data": {"id": "localization"}}
        urlopen.return_value = Response(json.dumps(expected).encode())

        result = asc.send("POST", "betaBuildLocalizations", {}, "token")

        self.assertEqual(result, expected)


class GetAllTests(unittest.TestCase):
    @mock.patch("app_store_connect.urllib.request.urlopen")
    def test_reads_all_pages(self, urlopen):
        urlopen.side_effect = [
            Response(
                json.dumps(
                    {
                        "data": [{"id": "first"}],
                        "links": {"next": f"{asc.API}/apps/app/betaGroups?cursor=next"},
                    }
                ).encode()
            ),
            Response(json.dumps({"data": [{"id": "second"}]}).encode()),
        ]

        result = asc.get_all("apps/app/betaGroups", {"limit": 200}, "token")

        self.assertEqual([item["id"] for item in result], ["first", "second"])
        self.assertEqual(urlopen.call_count, 2)

    @mock.patch("app_store_connect.urllib.request.urlopen")
    def test_refuses_a_pagination_link_to_another_host(self, urlopen):
        urlopen.return_value = Response(
            json.dumps(
                {"data": [], "links": {"next": "https://example.invalid/steal-token"}}
            ).encode()
        )

        with self.assertRaisesRegex(ValueError, "unsafe pagination URL"):
            asc.get_all("apps/app/betaGroups", {"limit": 200}, "token")

        self.assertEqual(urlopen.call_count, 1)


class RetryTests(unittest.TestCase):
    @mock.patch("app_store_connect.time.sleep")
    @mock.patch("app_store_connect.urllib.request.urlopen")
    def test_retries_transient_network_and_http_errors(self, urlopen, sleep):
        urlopen.side_effect = [
            urllib.error.URLError("The network connection was lost"),
            http_error(503),
            http_error(429, headers={"Retry-After": "12"}),
            Response(json.dumps({"data": []}).encode()),
        ]

        result = asc.get("builds", {"limit": 1}, "token")

        self.assertEqual(result, {"data": []})
        self.assertEqual(urlopen.call_count, 4)
        self.assertEqual([call.args[0] for call in sleep.call_args_list], [5, 10, 12])

    @mock.patch("app_store_connect.time.sleep")
    @mock.patch("app_store_connect.urllib.request.urlopen")
    def test_does_not_retry_client_errors(self, urlopen, sleep):
        for code in (401, 403, 404, 409):
            with self.subTest(code=code):
                urlopen.reset_mock()
                sleep.reset_mock()
                urlopen.side_effect = [http_error(code)]

                with self.assertRaises(urllib.error.HTTPError) as raised:
                    asc.get("builds", {"limit": 1}, "token")

                self.assertEqual(raised.exception.code, code)
                self.assertEqual(urlopen.call_count, 1)
                sleep.assert_not_called()

    @mock.patch("app_store_connect.time.sleep")
    @mock.patch("app_store_connect.urllib.request.urlopen")
    def test_raises_after_exhausting_retries(self, urlopen, sleep):
        urlopen.side_effect = [http_error(503) for _ in range(asc.RETRY_ATTEMPTS)]

        with self.assertRaises(urllib.error.HTTPError) as raised:
            asc.get("builds", {"limit": 1}, "token")

        self.assertEqual(raised.exception.code, 503)
        self.assertEqual(urlopen.call_count, asc.RETRY_ATTEMPTS)
        self.assertEqual(sleep.call_count, asc.RETRY_ATTEMPTS - 1)

    @mock.patch("app_store_connect.time.sleep")
    @mock.patch("app_store_connect.urllib.request.urlopen")
    def test_send_retries_dropped_connection(self, urlopen, sleep):
        urlopen.side_effect = [
            http.client.RemoteDisconnected("Remote end closed connection"),
            Response(b""),
        ]

        result = asc.send("POST", "builds/b/relationships/betaGroups", {}, "token")

        self.assertEqual(result, {})
        self.assertEqual(urlopen.call_count, 2)
        self.assertEqual(sleep.call_count, 1)

    @mock.patch("app_store_connect.time.sleep")
    @mock.patch("app_store_connect.urllib.request.urlopen")
    def test_send_with_single_attempt_does_not_retry(self, urlopen, sleep):
        urlopen.side_effect = [http.client.RemoteDisconnected("dropped")]

        with self.assertRaises(http.client.RemoteDisconnected):
            asc.send("POST", "betaAppReviewSubmissions", {}, "token", attempts=1)

        self.assertEqual(urlopen.call_count, 1)
        sleep.assert_not_called()

    def test_send_rejects_zero_attempts(self):
        with self.assertRaises(ValueError):
            asc.send("POST", "betaAppReviewSubmissions", {}, "token", attempts=0)


if __name__ == "__main__":
    unittest.main()
