# Security model

Jevil Deck can control your PC (input, audio, apps, screen capture), so it is built to be reachable only by the phone you paired.

- **Local only.** The browser editor listens on `127.0.0.1:8765` (this PC only).
- **LAN API over TLS.** The phone connects to TCP 8766. The server uses a self-signed certificate created on first start;
  the phone pins exactly that certificate and refuses any other.
- **Token on every request.** Each request must carry the 32-byte pairing token, compared in constant time; anything
  else gets 401.
- **Pairing happens over adb**, which needs physical access to an unlocked phone with debugging enabled. Nothing is
  paired over the network.
- **Discovery** (UDP 8767) only answers "where is the PC"; a spoofed answer gains nothing because of the pinned certificate.
- **Mic and trackpad** packets (UDP 8768, 8769) are authenticated with an HMAC of the token and protected against replay.
- **No cloud.** Nothing is sent outside your network, apart from weather and other web widgets you choose to add.

What you should do:

- Keep `pairing.json` private. If it leaks, delete it, restart the app (a new one is made) and pair again.
- Allow the firewall rules on the **Private** profile only (the script does this). Do not forward these ports on your router.

Found a vulnerability? See [SECURITY.md](../SECURITY.md).
