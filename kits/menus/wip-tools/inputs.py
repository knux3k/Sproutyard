import json, sys
# steps: list of (button, gap_ticks_after)
def make(path, steps, start=3, hold=1):
    ev=[]; t=start
    for b,gap in steps:
        ev.append({"input":b,"tick":t,"value":1}); ev.append({"input":b,"tick":t+hold,"value":0}); t+=hold+gap
    json.dump({"events":ev,"format":"marionette.input-events","version":1},open(path,"w"),indent=2); open(path,"a").write("\n"); return t
D,U,L,R,A,B,S="pad:DPadDown","pad:DPadUp","pad:DPadLeft","pad:DPadRight","pad:South","pad:East","pad:Start"
if __name__=="__main__":
    steps=[(D,3),(A,4),(A,4),(D,3),(A,4),(D,3),(R,3),(D,3),(A,4)]
    print(make("/tmp/gen/a.inputs.json",steps))
