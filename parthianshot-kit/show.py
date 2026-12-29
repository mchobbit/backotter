import json,sys
d=json.load(open(sys.argv[1])); r=d.get('result',d); r=json.loads(r) if isinstance(r,str) else r
for x in r:
    print('=====',x['f'],x['n'],'stop=',x.get('stop'))
    for t in x.get('table') or []: print('  ',t['group'],t['original'],t['medium'],t['high'],'->',t['winner'])
    p=x.get('proof') or {}
    if p: print(' proof planted',p['bugs_planted'],'old',p['old_caught'],*[(w,p[w]['identical'],p[w]['bugs_caught'],p[w]['bugs_missed_that_old_caught'],p[w].get('slower_groups')) for w in('medium','high')])
    F=x.get('final') or {}
    for k in ('status','identical','code_lines_before','code_lines_after','bugs_planted','old_tests_caught','new_tests_caught','caught_by_old_missed_by_new','speed','crate_tests'): print(' ',k,':',str(F.get(k))[:900])
    for k in('glue','doubts'):
        for g in F.get(k,[]): print('  -',k[0],str(g)[:420])
    v=(x.get('verdict') or {}).get('bugs',[])
    for g in v: print('  * judge bug:',g[:300])
    for w in x.get('reviews') or []:
        for g in w.get('findings') or []: print('  R%d'%w['round'],g['kind'],g['where'][:120],'|',g['what'][:300])
        for g in (w.get('mend') or {}).get('per_finding',[]): print('     mend:',g[:300])
