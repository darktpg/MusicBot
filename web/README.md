# MusicBot – Web-Dashboard

Vite + React + TypeScript + Tailwind + [shadcn/ui](https://ui.shadcn.com) (Base UI).

```bash
npm install
npm run dev     # http://localhost:5173, leitet /api an 127.0.0.1:8099 weiter (Bot mit [web] port = 8099 starten)
npm run build   # schreibt ../static/index.html (eine Datei, wird in die Rust-Binary eingebettet)
```

`static/index.html` ist eingecheckt, damit der Bot ohne Node gebaut werden kann – nach Änderungen am
Dashboard also `npm run build` ausführen und die Datei mit committen.
