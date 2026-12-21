import json, subprocess, math, sys
from pathlib import Path
from jsonschema.validators import validator_for
root=Path(__file__).resolve().parent
# Pass an explicit request schema file when running outside the original checkout.
schema=json.loads(Path(sys.argv[1]).read_bytes()) if len(sys.argv)>1 else json.loads(subprocess.check_output(['git','-C',str(root.parent.parent/'engine3d-review'),'show','103afdc:schemas/request.v1.json']))
validate=validator_for(schema)(schema).validate
def op(name,**kw): return dict(op=name,**kw)
def box(id,size): return op('mesh.box',id=id,size=size)
def node(id,mesh,pos=None,**kw):
    if pos is not None: kw['translation']=pos
    return op('node.create',id=id,mesh=mesh,**kw)
def save(scene,ops,outputs):
    req=dict(version=1,scene=scene,ops=ops,outputs=outputs)
    validate(dict(req,ops=[o for o in ops if not o['op'].startswith('constraint.')]))
    fmt=lambda x:json.dumps(x,separators=(',',':'))
    block=lambda xs:',\n    '.join(map(fmt,xs))
    s='{"version":1,"scene":'+fmt(scene)+',\n  "ops":[\n    '+block(ops)+'\n  ],\n  "outputs":[\n    '+block(outputs)+'\n  ]\n}'
    assert json.loads(s)==req
    (root/(scene+'.json')).write_text(s+'\n')
    return s
chairs=['east','north','west','south']
ops=[box('slab',[1.4,.1,1.4]),box('post',[.3,.7,.3]),node('table','slab',[0,.75,0]),node('base','post',[0,-.4,0],parent='table'),box('seat',[.46,.46,.46]),box('back',[.06,.48,.46])]
for i,id in enumerate(chairs):
    ops.extend([node(id,'seat',[0,.23,0],rotation_euler_deg=[0,90*i,0]),node(id+'_back','back',[.2,.47,0],parent=id)])
ops.extend([op('mesh.cylinder',id='stem',radius=.06,height=.3),node('lamp','stem'),op('mesh.cylinder',id='shade',radius=.17,top_radius=.1,height=.18),node('hood','shade',[0,.24,0],parent='lamp'),op('constraint.circle',id='ring',nodes=chairs,target='table',radius=1.1),op('constraint.rest',id='support',node='lamp',target='table'),op('camera.frame',id='view')])
a=save('dining',ops,[dict(kind='inspect'),dict(kind='check'),dict(kind='render',camera='view')])
ops=[box('board',[.8,.04,.3]),node('shelf','board',[0,.02,0])]
for id,w in zip('abc',[.08,.12,.1]):
    ops.extend([box(id+'_mesh',[w,.24,.18]),node(id,id+'_mesh',[0,.14,0],parent='shelf')])
ops.append(op('constraint.line',id='row',nodes=list('abc'),target='shelf',gap=.02))
b=save('books',ops,[dict(kind='inspect'),dict(kind='check')])
c=save('follow',[box('body',[2,1,1]),node('car','body',[-2,.5,0]),op('track.set',node='car',path='translation',keys=[[0,[-2,.5,0]],[60,[2,.5,0]]]),op('camera.look_at',id='cam',eye=[0,.5,5],target=[0,.5,0],vertical_fov_deg=60),op('constraint.frame',id='follow_car',camera='cam',target='car',direction=[0,0,1],margin=.2)],[dict(kind='inspect',frame=30),dict(kind='render',camera='cam',frames=[0,30,60],size=[512,512]),dict(kind='export',format='glb',animation=True)])
assert math.isclose(.5+1.2/math.tan(math.pi/6),2.578460969082653)
assert all(math.isclose(x,y) for x,y in zip([-.17+.04,-.17+.08+.02+.06,.17-.05],[-.13,-.01,.12]))
print('Validated existing operations and outputs, JSON round trips and reference arithmetic.')
import re
from jsonschema import Draft202012Validator
ident={'type':'string','minLength':1}
num={'type':'number'}
nonneg=dict(num,minimum=0)
def vec(n): return {'type':'array','items':num,'minItems':n,'maxItems':n}
props=dict(node=ident,camera=ident,target=ident,nodes={'type':'array','items':ident,'uniqueItems':True,'minItems':2},axis={'enum':list('xyz')},face={'enum':['min','center','max']},plane=num,start_deg=num,point=vec(3),direction=vec(3),up=vec(3),aspect=dict(num,minimum=.05,maximum=20),gap=nonneg,margin=nonneg,radius=dict(num,exclusiveMinimum=0))
props['to']=props['face']
defs={'id':ident,**props}
choices=[]
def rule(name,req='',opts='',**special):
    fields={'op':{'const':'constraint.'+name}}
    for key in ['id',*req.split(),*opts.split()]:
        fields[key]=special.get(key,{'$ref':'#/$defs/'+key})
    choices.append(dict(type='object',properties=fields,required=['op','id',*req.split()],additionalProperties=False))
pair='node target'
rule('rest',pair,'offset gap',offset=vec(2))
rule('align',pair+' axis','face to offset',offset=num)
rule('offset',pair+' offset',offset=vec(3))
rule('inside',pair,'margin')
rule('look_at','camera target','up')
rule('mirror',pair,'axis plane')
rule('line','nodes target','axis gap')
rule('circle','nodes target radius','start_deg')
rule('attach',pair,'point')
rule('frame','camera target','direction up aspect margin',margin=dict(nonneg,maximum=4))
rule('delete')
proposal={'$schema':'https://json-schema.org/draft/2020-12/schema','title':'Proposed constraint op shapes. Scene references and numeric semantics require runtime validation.','$defs':defs,'oneOf':choices}
Draft202012Validator.check_schema(proposal)
v=Draft202012Validator(proposal)
(root/'constraint-op.schema.json').write_text(json.dumps(proposal,indent=2)+'\n')
doc=(root/'SPEC.md').read_text(encoding='utf-8-sig')
blocks=[json.loads(raw) for raw in re.findall(r'```json\s*(.*?)\s*```',doc,re.S)]
assert [x for x in blocks if 'version' in x]==list(map(json.loads,[a,b,c]))
inline=[json.loads(raw) for raw in re.findall(r'`(\{"op":"constraint\..*?\})`',doc)]
assert len(inline)==11
for entry in inline+[blocks[1]['constraints'][0]['op']]: v.validate(entry)
for request in map(json.loads,[a,b,c]):
    for entry in request['ops']:
        if entry['op'].startswith('constraint.'): v.validate(entry)
for invalid in [dict(inline[1],gap=-1),dict(inline[1],offset=[0,1,2]),dict(inline[1],typo=0),dict(json.loads(b)['ops'][-1],nodes=['a','a'])]:
    assert not v.is_valid(invalid)
for widths,expected in [([.08,.12,.1],[-.13,-.01,.12]),([.08,.18,.1],[-.16,-.01,.15])]:
    cursor=-(sum(widths)+.04)/2
    for w,x in zip(widths,expected):
        assert math.isclose(cursor+w/2,x)
        cursor+=w+.02
for frame in range(61):
    x=-2+frame/15
    d=.5+1.2/math.tan(math.pi/6)
    for dx in [-1,1]:
        for dy in [-.5,.5]:
            for z in [-.5,.5]:
                assert max(abs((x+dx)-x),abs(dy))/((d-z)*math.tan(math.pi/6))<=1/1.2+1e-12
print('Proposed schema, inline ops, negative fixtures, matching embedded examples, row reflow and 61 camera fits passed.')
