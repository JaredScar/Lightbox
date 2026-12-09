"""Mask Immich credential headers in a mitmproxy capture."""

from mitmproxy import http

SECRET_HEADERS = {
    "authorization",
    "cookie",
    "x-api-key",
    "x-immich-user-token",
    "x-immich-session-token",
    "x-immich-share-key",
    "x-immich-share-slug",
}


def request(flow: http.HTTPFlow) -> None:
    _redact(flow.request.headers)


def response(flow: http.HTTPFlow) -> None:
    if flow.response is not None:
        _redact(flow.response.headers)


def _redact(headers: http.Headers) -> None:
    for name in list(headers.keys()):
        if name.lower() in SECRET_HEADERS:
            headers[name] = "[redacted]"
