#!/usr/bin/python3
import os, sys, socket, signal
args = sys.argv[1:]
if args == ['--version']:
 print('codex-cli 0.174.0'); sys.exit(0)
if args[-2:] == ['login', '--device-auth']:
 account = open(os.path.join(os.environ['HOME'], 'next-account')).read().strip()
 import json
 with open(os.path.join(os.environ['CODEX_HOME'], 'auth.json'), 'w') as f:
  json.dump({'tokens':{'account_id':account,'access_token':'fresh-'+account,'refresh_token':'fresh-refresh-'+account}}, f)
 sys.exit(0)
if args[:2] == ['app-server', 'daemon']:
 sys.exit(1)
if args[:1] == ['app-server']:
 if os.path.exists(os.path.join(os.environ['HOME'], 'hang-a-start')) and __import__('json').load(open(os.path.join(os.environ['CODEX_HOME'],'auth.json')))['tokens']['account_id'] == 'a':
  import ctypes, time
  ctypes.CDLL(None).prctl(1, 9)
  open(os.path.join(os.environ['HOME'], 'hung-target-pid'), 'w').write(str(os.getpid()))
  while True: time.sleep(1)
 if os.path.exists(os.path.join(os.environ['HOME'], 'fail-all-restarts')): sys.exit(9)
 if os.path.exists(os.path.join(os.environ['HOME'], 'fail-b-slow')) and __import__('json').load(open(os.path.join(os.environ['CODEX_HOME'],'auth.json')))['tokens']['account_id'] == 'b':
  __import__('time').sleep(1.5); sys.exit(9)
 path = args[-1].removeprefix('unix://')
 with open(os.path.join(os.environ['HOME'], 'daemon-identity.json'), 'w') as identity_file:
  import json
  json.dump({key: os.environ.get(key, 'unset') for key in (
   'AIFUEL_CODEX_DAEMON', 'AIFUEL_CODEX_ENDPOINT', 'AIFUEL_CODEX_BACKEND_SOCKET',
   'AIFUEL_CODEX_BIN', 'CODEX_HOME', 'TMUX', 'TMUX_PANE')}, identity_file)
 try: os.unlink(path)
 except FileNotFoundError: pass
 s = socket.socket(socket.AF_UNIX); s.bind(path); s.listen()
 with open(os.path.join(os.environ['HOME'],'server.log'),'a') as f: f.write(__import__('json').load(open(os.path.join(os.environ['CODEX_HOME'],'auth.json')))['tokens']['account_id']+'\n')
 with open(os.path.join(os.environ['HOME'],'sqlite.log'),'a') as f: f.write(os.environ['CODEX_SQLITE_HOME']+'\n')
 def stop(*_):
  if os.path.exists(os.path.join(os.environ['HOME'], 'delay-drain')):
   __import__('time').sleep(3)
  s.close(); os.unlink(path); sys.exit(0)
 signal.signal(signal.SIGHUP, stop)
 def handle(c):
  try:
   c.settimeout(2)
   request = c.recv(4096).decode('ascii')
   if 'Sec-WebSocket-Key:' not in request: return
   import base64, hashlib
   key = next(l.split(':',1)[1].strip() for l in request.split('\r\n') if l.lower().startswith('sec-websocket-key:'))
   accept = base64.b64encode(hashlib.sha1((key+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').encode()).digest()).decode()
   c.sendall(('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: '+accept+'\r\n\r\n').encode())
   while True:
    header = c.recv(2)
    if not header or header[0] & 15 == 8: return
    length = header[1] & 127
    if length == 126: length = int.from_bytes(c.recv(2), 'big')
    mask = c.recv(4)
    payload = b''
    while len(payload) < length: payload += c.recv(length-len(payload))
    payload = bytes(b ^ mask[i % 4] for i,b in enumerate(payload))
    message = __import__('json').loads(payload)
    if 'id' not in message: continue
    method = message['method']
    if method == 'thread/loaded/list' and os.path.exists(os.path.join(os.environ['HOME'], 'stall-inspection')):
     open(os.path.join(os.environ['HOME'], 'stall-entered'), 'w').close()
     notification = b'{"method":"thread/updated","params":{}}'
     while True:
      c.sendall(bytes([0x81,len(notification)]) + notification)
      __import__('time').sleep(0.05)
    result = {}
    if method == 'thread/list':
     with open(os.path.join(os.environ['HOME'], 'thread-list.jsonl'), 'a') as f: f.write(__import__('json').dumps(message['params'])+'\n')
     if os.path.exists(os.path.join(os.environ['HOME'], 'hang-thread-list')):
      open(os.path.join(os.environ['HOME'], 'thread-list-entered'), 'w').close()
      __import__('time').sleep(5)
     expected_cwd = open(os.path.join(os.environ['HOME'], 'expected-cwd')).read().strip()
     matches = message['params'].get('currentAccountOnly') == False and message['params'].get('cwd') == expected_cwd and message['params'].get('sourceKinds') == ['cli', 'vscode']
     database_only = message['params'].get('useStateDbOnly') == True
     thread_id = '00000000-0000-4000-8000-000000000002' if message['params'].get('modelProviders') == [] else '00000000-0000-4000-8000-000000000001'
     if os.path.exists(os.path.join(os.environ['HOME'], 'bad-thread-id')): thread_id = '--dangerously-bypass-approvals-and-sandbox'
     data = [{'id': thread_id, 'path': os.path.join(os.environ['HOME'], '.codex', 'sessions', 'resume-last.jsonl')}] if matches and not (database_only and os.path.exists(os.path.join(os.environ['HOME'], 'scan-fallback'))) else []
     result = {'data': data, 'nextCursor': None}
    if method == 'thread/loaded/list': result = {'data': (['title-thread', 'blank-thread'] if os.path.exists(os.path.join(os.environ['HOME'], 'title-state')) else ['blank-thread']), 'nextCursor': None}
    if method == 'thread/read' and message['params']['threadId'] == 'title-thread':
     state = open(os.path.join(os.environ['HOME'], 'title-state')).read().strip()
     result = {'thread': {'id': 'title-thread', 'threadSource': 'thread_title', 'ephemeral': True, 'status': {'type': state}, 'path': None}}
    if method == 'thread/read' and message['params']['threadId'] != 'title-thread':
     rollout_path = os.path.join(os.environ['CODEX_HOME'], 'sessions', 'blank.jsonl')
     if message['params']['includeTurns']:
      open(rollout_path, 'w').write('saved thread')
      reply = __import__('json').dumps({'id': message['id'], 'error': {'code': -32601, 'message': 'list_turns unsupported'}}).encode()
      c.sendall(bytes([0x81,len(reply)]) + reply)
      continue
     result = {'thread': {'id': 'blank-thread', 'ephemeral': False, 'status': {'type': 'idle'}, 'path': rollout_path}}
    reply = __import__('json').dumps({'id': message['id'], 'result': result}).encode()
    if len(reply) >= 126:
     c.sendall(bytes([0x81, 126]) + len(reply).to_bytes(2,'big') + reply)
     continue
    c.sendall(bytes([0x81,len(reply)]) + reply)
  except (InterruptedError, OSError):
   pass
  finally:
   c.close()
 import threading
 while True:
  try:
   c,_ = s.accept()
   threading.Thread(target=handle, args=(c,), daemon=True).start()
  except (InterruptedError, OSError): pass
if args and args[0] == '--remote':
 with open(os.path.join(os.environ['HOME'],'tui.log'),'w') as f: f.write(' '.join(args))
 sys.exit(0)
sys.exit(2)
