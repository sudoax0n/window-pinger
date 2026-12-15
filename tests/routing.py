"""Regression test with a throwaway CPA, two fake accounts and localhost-only upstreams."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import http.client, json, os, pathlib, shutil, socket, subprocess, tempfile, threading, time
hits=[]
class Handler(BaseHTTPRequestHandler):
    def log_message(self,*a): pass
    def do_POST(self):
        request=json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        hits.append((self.headers.get("Authorization"),request["model"],request["reasoning"]["effort"]))
        self.send_response(429)
        self.send_header("Content-Type","application/json")
        self.end_headers()
        self.wfile.write(b'{"error":{"message":"fixture unavailable"}}')
def run():
    upstream=ThreadingHTTPServer(("127.0.0.1",0),Handler)
    threading.Thread(target=upstream.serve_forever,daemon=True).start()
    with tempfile.TemporaryDirectory() as folder:
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0))
            port=sock.getsockname()[1]
        base="http://127.0.0.1:"+str(upstream.server_port)+"/v1"
        model="gpt-6-luna"
        account={"api-key":"fake-primary","prefix":"windowping","priority":300,"base-url":base,"models":[{"name":model,"alias":model}]}
        other={**account,"api-key":"fake-spare","priority":10,"prefix":""}
        config={"port":port,"host":"127.0.0.1","auth-dir":folder+"/auth","api-keys":["test-only"],"codex-api-key":[account,other],"remote-management":{"disable-control-panel":True},"routing":{"strategy":"fill-first","session-affinity":True},"force-model-prefix":False,"request-retry":3,"max-retry-credentials":0,"quota-exceeded":{"switch-project":True,"switch-preview-model":True},"max-retry-interval":1}
        path=pathlib.Path(folder)/'test.yaml'
        path.write_text(json.dumps(config))
        env={k:v for k,v in os.environ.items() if k.upper() in ('PATH','SYSTEMROOT','TEMP','TMP','WINDIR','COMSPEC','SYSTEMDRIVE')}
        env.update(HTTP_PROXY="http://127.0.0.1:1",HTTPS_PROXY="http://127.0.0.1:1",NO_PROXY="127.0.0.1")
        proc=subprocess.Popen([os.environ.get('WINDOW_PINGER_CPA_EXE') or shutil.which('cli-proxy-api') or 'cli-proxy-api.exe','-config',str(path),'-local-model'],cwd=folder,env=env,creationflags=subprocess.CREATE_NO_WINDOW,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def request(name=None):
            conn=http.client.HTTPConnection("127.0.0.1",port,timeout=12)
            payload=json.dumps({"model":name,"input":"fixture","reasoning":{"effort":"low"},"stream":False}) if name else None
            conn.request("POST" if name else "GET","/v1/responses" if name else "/v1/models",payload,{"Authorization":"Bearer test-only","Content-Type":"application/json"})
            r=conn.getresponse()
            data=r.read()
            conn.close()
            return r.status,data
        try:
            for _ in range(70):
                try:
                    ids=[x['id'] for x in json.loads(request()[1])['data']]
                    if model in ids:break
                except OSError:pass
                time.sleep(.12)
            print('catalogue',ids)
            assert model in ids and "windowping/"+model in ids
            print('unknown route',request("missing/"+model)[0]);assert not hits
            print('unavailable route',request("windowping/"+model)[0],hits)
            assert hits and set(hits)=={("Bearer fake-primary",model,"low")}
            print('regular route',request(model)[0],hits[-1])
            assert hits[-1][0]=='Bearer fake-spare'
        finally:
            proc.terminate();proc.wait(5);upstream.shutdown()
if __name__=='__main__':run()

