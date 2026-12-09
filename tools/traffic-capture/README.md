# Traffic capture

No flows are stored here. Phase 0's capture was not done, so there is no ranked list of endpoints the mobile app actually called.

When you do capture against an upstream v3.4.2 server:

```sh
mitmdump -s tools/traffic-capture/redact.py -w tools/traffic-capture/flows.mitm
```

`flows.mitm` is gitignored (`*.log` does not cover it). Do not commit a dump until you have opened it and confirmed tokens, passwords, and photo bytes are gone. `redact.py` masks common credential headers. It does not remove file bodies.

After a capture, count methods and paths and write the ranking in this directory. Do not invent frequencies from the OpenAPI file.
