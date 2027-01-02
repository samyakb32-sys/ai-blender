"""Bones and things led by constraints, chains that reach (IK) and values moved by drivers.
Run: blender -b --factory-startup --python rig.py -- rig4.blend"""
import bpy,math,sys,os,json
from mathutils import Vector
out=sys.argv[-1]
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.context.preferences.filepaths.use_scripts_auto_execute=True
sc=bpy.context.scene; sc.render.fps=24; sc.frame_end=30
FRAMES=(1,8,15,30); NEW=bpy.app.version[0]>4
red=bpy.data.materials.new('red'); count=[0]; only=os.environ.get('ONLY')
def box(name,x=.06,y=.3,z=.03):
    m=bpy.data.meshes.new(name); V=[(a*x,b*y,c*z+.02*a) for c in(-1,1) for b in(0,1) for a in(-1,1)]
    m.from_pydata(V,[],[(0,2,3,1),(4,5,7,6),(0,1,5,4),(2,6,7,3),(0,4,6,2),(1,3,7,5)]); m.materials.append(red); return m
MESH=box('box'); BIG=box('big',.2,.5,.1)
def add(name,data=None,at=(0,0,0),up=None):
    o=bpy.data.objects.new(name,data); sc.collection.objects.link(o); o.location=at; o.parent=up; return o
def keys(o,path,*v,at=(1,15,30),i=-1):
    for f,x in zip(at,v): setattr(o,path,x) if i<0 else getattr(o,path).__setitem__(i,x); o.keyframe_insert(path,frame=f,index=i)
def spot():
    k=count[0]; count[0]+=1; return Vector((k%12*3,k//12*3,0))
CHAIN=[('a',(0,0,0),(.1,0,.6),None,.3),('b',(.1,0,.6),(.2,.3,1.1),'a',.5),('c',(.2,.3,1.1),(0,.5,1.5),'b',-.4)]
# The same with the second bone apart from the first.
LOOSE=[CHAIN[0],('b',(.15,.1,.65),(.25,.4,1.15),'a',.5),('c',(.25,.4,1.15),(.05,.6,1.55),'b',-.4)]
def rig(name,bones=CHAIN,show=None,at=None,turn=(.1,.2,.4),size=(1.1,1.1,1.1)):
    d=bpy.data.armatures.new(name); o=add(name,d,spot() if at is None else at); o.rotation_euler=turn; o.scale=size
    bpy.context.view_layer.objects.active=o; bpy.ops.object.mode_set(mode='EDIT')
    for n,h,t,p,r in bones:
        e=d.edit_bones.new(n); e.head=h; e.tail=t; e.roll=r
        if p: e.parent=d.edit_bones[p]; e.use_connect=(e.parent.tail-e.head).length<1e-5
    bpy.ops.object.mode_set(mode='OBJECT')
    for n,*_ in bones:
        o.pose.bones[n].rotation_mode='XYZ'
        if show is None or n in show:
            c=add(name+'_'+n,MESH); c.parent=o; c.parent_type='BONE'; c.parent_bone=n
    return o
def wave(o,*names,by=.4):
    """Its bones turn."""
    for k,n in enumerate(names): keys(o.pose.bones[n],'rotation_euler',(0,0,0),(by,.2+.1*k,-by),(-.2,by,.3))
# What the others follow: one that hangs on something, one bone of a rig, all turning and moving.
hold=add('hold',None,(.5,.2,.1)); hold.rotation_euler=(.3,-.2,.5); hold.scale=(1.2,1.2,1.2)
goal=add('goal',None,up=hold); keys(goal,'location',(1.5,.6,.5),(.4,1.3,1.2),(-.8,.9,.3)); keys(goal,'rotation_euler',(0,0,0),(.5,.3,-.4),(1,-.5,.8)); keys(goal,'scale',(1,1,1),(1.3,1.1,.9),(.8,1,1.2))
lead=rig('lead',LOOSE,at=(0,0,0)); wave(lead,'a','b'); keys(lead.pose.bones['b'],'location',(0,0,0),(.1,.1,.1),(0,.2,0)) 
keys(lead.pose.bones['c'],'scale',(1,1,1),(1.2,.9,1.1),(1,1.4,1))
from_=add('from_',None); keys(from_,'location',(0,0,0),(1.5,.5,-.3),(-1,.8,.6)); keys(from_,'rotation_euler',(0,0,0),(.6,-.4,1.2),(-.3,.5,2.5)); from_['num']=.5
for f,v in((1,.5),(15,1.2),(30,-.4)): from_['num']=v; from_.keyframe_insert('["num"]',frame=f)
def setup(c,target,kw):
    if hasattr(c,'target') and target!='none':
        c.target=lead if target in'abc' else from_ if target=='from' else goal
        if target in'abc': c.subtarget=target
    for k,v in kw.items(): setattr(c,k,v)
def near(o): return Vector(o.location)
def both(name,kind,target='goal',where='bone thing hung',**kw):
    """The same constraint on a bone, a thing alone and a thing that hangs on another."""
    if only and not name.startswith(only): count[0]+=1; return
    if 'bone' in where:
        o=rig('b_'+name,CHAIN if name in('locpart','rot','stretch','child','all') else LOOSE,show='bc',at=(0,0,0)); wave(o,'a','b'); setup(o.pose.bones['b'].constraints.new(kind),target,kw)
    for w in ('thing','hung'):
        if w not in where: continue
        o=add(w[0]+'_'+name,BIG,(.3,.4,.2),hold if w=='hung' else None); keys(o,'rotation_euler',(.2,.1,.3),(.7,.2,-.4),(0,-.6,.1)); keys(o,'location',(.3,.4,.2),(-.3,.5,.7),(.2,-.6,.4)); o.scale=(1.1,.9,1.3) if name!='allAFTER_FULL' else (1.1,1.1,1.1)
        setup(o.constraints.new(kind),target,kw)
L=dict(owner_space='LOCAL',target_space='LOCAL')
both('loc','COPY_LOCATION'); both('locbone','COPY_LOCATION','b',head_tail=.7); both('locsome','COPY_LOCATION',use_y=False,invert_x=True,use_offset=True); both('loclocal','COPY_LOCATION','b',**L); both('locpart','COPY_LOCATION',influence=.4)
both('rot','COPY_ROTATION'); both('rotbone','COPY_ROTATION','b'); both('rotlocal','COPY_ROTATION','b',**L); both('rotsome','COPY_ROTATION',use_y=False,invert_z=True); both('rotpart','COPY_ROTATION','b',influence=.35,**L)
for m in('ADD','BEFORE','AFTER'): both('rot'+m,'COPY_ROTATION','b',mix_mode=m,**L)
both('rotorder','COPY_ROTATION','b',euler_order='ZXY',use_x=False)
both('size','COPY_SCALE'); both('sizeoff','COPY_SCALE','c',use_offset=True,**L); both('sizeone','COPY_SCALE','c',use_make_uniform=True,power=2.); both('sizeadd','COPY_SCALE','c',use_offset=True,use_add=True,use_x=False)
both('all','COPY_TRANSFORMS'); both('alllocal','COPY_TRANSFORMS','c',**L); both('allpart','COPY_TRANSFORMS','b',influence=.5)
for m in('BEFORE_FULL','BEFORE','AFTER','AFTER_SPLIT','BEFORE_SPLIT','AFTER_FULL'): both('all'+m,'COPY_TRANSFORMS','b',mix_mode=m,**L)
both('limloc','LIMIT_LOCATION','none',use_min_x=True,min_x=.1,use_max_z=True,max_z=.3); both('limloclocal','LIMIT_LOCATION','none',use_max_x=True,max_x=-.1,use_min_z=True,min_z=.3,owner_space='LOCAL')
both('limrot','LIMIT_ROTATION','none',use_limit_x=True,min_x=-.1,max_x=.2,owner_space='LOCAL'); both('limrotall','LIMIT_ROTATION','none',use_limit_x=True,max_x=.3,use_limit_y=True,min_y=-.1,use_limit_z=True,max_z=.2); both('limrotparent','LIMIT_ROTATION','none',use_limit_z=True,max_z=.1,owner_space='LOCAL_WITH_PARENT',where='bone')
both('limsize','LIMIT_SCALE','none',use_max_x=True,max_x=.8,use_min_y=True,min_y=1.2,owner_space='LOCAL')
for m in('INSIDE','OUTSIDE','ONSURFACE'): both('dist'+m,'LIMIT_DISTANCE',limit_mode='LIMITDIST_'+m,distance=1.)
both('volume','MAINTAIN_VOLUME','none',volume=2.,owner_space='LOCAL'); both('volumeone','MAINTAIN_VOLUME','none',mode='SINGLE_AXIS',free_axis='SAMEVOL_X')
both('damp','DAMPED_TRACK'); both('dampneg','DAMPED_TRACK','c',track_axis='TRACK_NEGATIVE_Z',head_tail=1.)
both('lock','LOCKED_TRACK',track_axis='TRACK_Y',lock_axis='LOCK_Z'); both('lockx','LOCKED_TRACK',track_axis='TRACK_NEGATIVE_Z',lock_axis='LOCK_X')
both('track','TRACK_TO',track_axis='TRACK_Y',up_axis='UP_Z'); both('trackz','TRACK_TO',track_axis='TRACK_X',up_axis='UP_Y',use_target_z=True)
both('stretch','STRETCH_TO',rest_length=.6); both('stretchx','STRETCH_TO',rest_length=.6,volume='VOLUME_X',keep_axis='PLANE_Z',bulge=.5); both('stretchno','STRETCH_TO',rest_length=.6,volume='NO_VOLUME'); both('stretchlim','STRETCH_TO',rest_length=.6,use_bulge_min=True,bulge_min=.9,use_bulge_max=True,bulge_max=1.1,keep_axis='SWING_Y')
both('child','CHILD_OF','from'); both('childbone','CHILD_OF','b'); both('childsome','CHILD_OF',use_rotation_x=False,use_rotation_y=False,use_scale_x=False,use_scale_y=False,use_scale_z=False,use_location_z=False)
both('floor','FLOOR',floor_location='FLOOR_Z',offset=.1); both('floorturn','FLOOR',floor_location='FLOOR_NEGATIVE_X',use_rotation=True)
both('pivot','PIVOT',rotation_range='ALWAYS_ACTIVE'); both('pivotoff','PIVOT','none',offset=(.2,.1,.3),rotation_range='ALWAYS_ACTIVE')
both('change','TRANSFORM',map_from='ROTATION',from_min_x_rot=-.5,from_max_x_rot=1.,map_to='LOCATION',map_to_z_from='X',to_min_z=-.2,to_max_z=.6)
both('changerot','TRANSFORM',map_from='LOCATION',from_min_x=-1,from_max_x=1.,map_to='ROTATION',map_to_y_from='X',to_min_y_rot=-.5,to_max_y_rot=.6,**L); both('changefar','TRANSFORM',map_from='SCALE',from_min_x_scale=1,from_max_x_scale=1.1,map_to='SCALE',map_to_x_from='X',to_min_x_scale=1,to_max_x_scale=1.2,use_motion_extrapolate=True,mix_mode_scale='MULTIPLY')
both('changeloc','TRANSFORM','b',map_from='LOCATION',from_min_y=-1,from_max_y=1.,map_to='LOCATION',map_to_x_from='Y',to_min_x=-.5,to_max_x=.6,mix_mode='REPLACE')
# An action that a movement steers.
def strip(o,name):
    """Keys of one bone as an action of its own, no longer played."""
    b=o.pose.bones['b']; b.keyframe_insert('rotation_euler',frame=0); r=tuple(b.rotation_euler); b.rotation_euler=(.9,.2,-.3); b.location=(0,0,.0); b.keyframe_insert('rotation_euler',frame=20); b.keyframe_insert('scale',frame=0); b.scale=(1.3,1,1); b.keyframe_insert('scale',frame=20); b.scale=(1,1,1); b.rotation_euler=r
    a=o.animation_data.action; a.name=name; o.animation_data.action=None; a.use_fake_user=True; return a
def acted(name,**kw):
    if only and not name.startswith(only): return
    o=rig('b_'+name,LOOSE,show='bc',at=(0,0,0)); a=strip(o,name); wave(o,'a','b',by=.2); c=o.pose.bones['b'].constraints.new('ACTION'); c.target=goal; c.action=a; c.frame_start=0; c.frame_end=20; c.min=-1; c.max=1.5; c.transform_channel='LOCATION_X'
    if NEW and hasattr(c,'action_slot') and c.action_slot is None: c.action_slot=a.slots[0]
    for k,v in kw.items(): setattr(c,k,v)
acted('act',mix_mode='BEFORE_SPLIT' if NEW else 'BEFORE',target_space='LOCAL'); acted('actafter',mix_mode='AFTER_SPLIT' if NEW else 'AFTER',target_space='LOCAL'); acted('actturn',transform_channel='ROTATION_Z',min=-40,max=50,target_space='LOCAL',mix_mode='AFTER_FULL'); acted('acttime',use_eval_time=True,eval_time=.6)
def many(name,kw={},**w):
    if only and not name.startswith(only): return
    o=rig('b_'+name,LOOSE,show='bc',at=(0,0,0)); wave(o,'a','b'); c=o.pose.bones['b'].constraints.new('ARMATURE')
    for b,x in w.items(): t=c.targets.new(); t.target=lead; t.subtarget=b; t.weight=x
    for k,v in kw.items(): setattr(c,k,v)
many('arm',a=1.,c=.5); many('armone',b=1.)
# Chains that reach.
ARM=[('up',(0,0,0),(0,-.1,1),None,0),('low',(0,-.1,1),(0,0,2),'up',0),('hand',(0,0,2),(0,.3,2.2),'low',.2)]
TAIL=[('t%d'%i,(0,.02*i*i,.4*i),(0,.02*(i+1)**2,.4*i+.4),'t%d'%(i-1) if i else None,0) for i in range(5)]+[('end',(0,.5,2),(0,.5,2.3),'t4',0)]
def reach(name,bones,tip,goals,pole=None,tail=True,still=False,make=None,**kw):
    if only and not name.startswith(only): count[0]+=1; return
    o=rig('k_'+name,bones); p=spot(); count[0]-=1; g=add('to_'+name,None); keys(g,'location',*[o.location+Vector(x) for x in goals]); c=o.pose.bones[tip].constraints.new('IK'); c.target=g; c.use_tail=tail; c.chain_count=kw.pop('n',2); c.iterations=2000
    if pole: q=add('pole_'+name,None); keys(q,'location',*[o.location+Vector(x) for x in pole[0]]); c.pole_target=q; c.pole_angle=pole[1]
    for k,v in kw.items(): setattr(c,k,v)
    if make: make(o,c,g)
    return o
G=[(.3,.6,1.5),(.9,.2,1.2),(.2,-.9,.8)]; PO=[(.2,-3,1),(1,-3,1.5),(-2,-2,1)]
reach('plain',ARM,'low',G); reach('pole',ARM,'low',G,(PO,-math.pi/2)); reach('pole2',ARM,'low',G,(PO,.7)); reach('far',ARM,'low',[(3,1,1),(0,2.5,1.5),(1,-2,3)],(PO,-math.pi/2)); reach('head',ARM,'hand',G,(PO,-math.pi/2),tail=False,n=3)
reach('part',ARM,'low',G,(PO,-math.pi/2),influence=.5); reach('long',TAIL,'t4',G,n=0); reach('longpole',TAIL,'t4',G,(PO,-math.pi/2),n=0); reach('three',TAIL,'t4',[(.3,.9,1.6),(.6,.7,1.3),(-.2,.5,1.5)],n=3)
def turned(o,c,g): keys(g,'rotation_euler',(0,0,0),(.5,.3,.2),(-.6,.4,1)); k=o.pose.bones['hand'].constraints.new('COPY_ROTATION'); k.target=g
reach('hand',ARM,'low',G,(PO,-math.pi/2),make=turned)
def knee(o,c,g): b=o.pose.bones['low']; b.lock_ik_y=True; b.lock_ik_z=True
reach('knee',ARM,'low',G,make=knee)
def limits(o,c,g): b=o.pose.bones['low']; b.use_ik_limit_x=True; b.ik_min_x=-.9; b.ik_max_x=1.; b.lock_ik_y=True; b.lock_ik_z=True
reach('limits',ARM,'low',G,make=limits)
def stiff(o,c,g): b=o.pose.bones['t1']; b.ik_stiffness_x=.6; b.ik_stiffness_y=.6; b.ik_stiffness_z=.6
reach('stiff',TAIL,'t4',G,n=0,make=stiff)
def facing(o,c,g): keys(g,'rotation_euler',(0,0,0),(.5,.3,.2),(-.6,.4,1)); c.use_rotation=True
reach('facing',TAIL,'t4',[(.3,.6,1.5),(.5,.6,1.3),(.2,.9,1.1)],n=0,make=facing)
# Two arms of one body, which share its lowest bone.
BODY=[('hip',(0,0,0),(0,.1,.8),None,0),('l1',(0,.1,.8),(-.6,.1,1),'hip',0),('l2',(-.6,.1,1),(-1.1,0,1.1),'l1',0),('r1',(0,.1,.8),(.6,.1,1),'hip',0),('r2',(.6,.1,1),(1.1,0,1.1),'r1',0)]
def other(o,c,g): h=add('to_other',None); keys(h,'location',*[o.location+Vector(x) for x in((1,.3,1.3),(1.1,.1,.6),(.6,.6,1.5))]); k=o.pose.bones['r2'].constraints.new('IK'); k.target=h; k.chain_count=3; k.iterations=2000
reach('both',BODY,'l2',[(-1.,.2,1.2),(-.9,.5,1.5),(-1.3,0,.9)],n=3,make=other)
def switch(o,c,g):
    for f,v in((1,0),(8,1),(15,1),(30,0)): c.influence=v; c.keyframe_insert('influence',frame=f)
    wave(o,'up','low')
reach('switch',ARM,'low',G,(PO,-math.pi/2),make=switch)
# Led by bones of the same rig, in any order of them.
CTRL=ARM+[('foot',(0,0,2),(0,.6,2),None,0),('knee',(0,-1.5,1),(0,-1.8,1),None,0)]
if not only or 'own'.startswith(only):
    o=rig('k_own',CTRL[3:]+ARM); c=o.pose.bones['low'].constraints.new('IK'); c.target=o; c.subtarget='foot'; c.pole_target=o; c.pole_subtarget='knee'; c.pole_angle=-math.pi/2; c.chain_count=2; c.iterations=2000
    keys(o.pose.bones['foot'],'location',(0,0,0),(.3,.2,-.5),(-.4,-.6,-.9)); keys(o.pose.bones['foot'],'rotation_euler',(0,0,0),(.4,0,.3),(0,.7,0)); keys(o.pose.bones['knee'],'location',(0,0,0),(1,0,0),(-1,0,.5)); k=o.pose.bones['hand'].constraints.new('COPY_ROTATION'); k.target=o; k.subtarget='foot'
# A line that bones lie along.
if not only or 'spline'.startswith(only):
    cu=bpy.data.curves.new('wayline','CURVE'); cu.dimensions='3D'; s=cu.splines.new('BEZIER'); s.bezier_points.add(2)
    for p,(x,y,z,hx,hy) in zip(s.bezier_points,((0,0,0,.4,0),(1,.6,.5,.3,.4),(1.4,1.6,1.2,-.1,.5))): p.co=(x,y,z); p.handle_left=(x-hx,y-hy,z-.2); p.handle_right=(x+hx,y+hy,z+.2)
    w=add('wayline',cu); keys(w,'rotation_euler',(0,0,0),(.3,.2,.5),(-.5,.1,1))
    for n,kw in dict(line={},linefit=dict(y_scale_mode='NONE',use_curve_radius=False),lineown=dict(y_scale_mode='BONE_ORIGINAL',xz_scale_mode='BONE_ORIGINAL',use_curve_radius=False),linevol=dict(xz_scale_mode='VOLUME_PRESERVE',use_even_divisions=True)).items():
        o=rig('k_'+n,TAIL[:5],at=(0,0,0)); c=o.pose.bones['t4'].constraints.new('SPLINE_IK'); c.target=w; c.chain_count=5
        for k,v in kw.items(): setattr(c,k,v)
# A mesh pulled by a bone.
if not only or 'hook'.startswith(only):
    o=add('hooked',box('hooked',.4,.6,.3),(.2,.1,.3)); g=o.vertex_groups.new(name='g'); g.add([0,1,4,5],1,'REPLACE'); m=o.modifiers.new('h','HOOK'); m.object=lead; m.subtarget='b'; m.vertex_group='g'; m.falloff_type='NONE'; bpy.context.view_layer.update(); m.matrix_inverse=(o.matrix_world.inverted()@lead.matrix_world@lead.pose.bones['b'].matrix).inverted()
# Values that drivers work out.
def drive(name,expr,*vars,path='location',i=0,kind='SCRIPTED',on=None,keep=False):
    if only and not name.startswith(only): count[0]+=1; return
    o=on or add('d_'+name,BIG,spot()); f=(o.driver_add(path,i) if i>=0 else o.driver_add(path)); d=f.driver; d.type=kind; d.expression=expr
    for n,t,*a in vars:
        v=d.variables.new(); v.name=n; v.type=t
        for x,q in zip(v.targets,a):
            for k,z in q.items(): setattr(x,k,z)
    return f
one=lambda p,o=None: dict(id=o or from_,data_path=p); tr=lambda t,**k: dict(dict(id=from_,transform_type=t),**k)
drive('plain','var*2+1',('var','SINGLE_PROP',one('location.x'))); drive('index','-var',('var','SINGLE_PROP',one('location[1]')),i=1); drive('prop','num**2 if num>0 else -1',('num','SINGLE_PROP',one('["num"]'))); drive('time','sin(frame/8)*2'); drive('maths','min(a,b,.3)+max(0,abs(a))*clamp(b)+lerp(1,2,.5)-(a<b and b<=1.3)+fmod(7.5,2)+floor(b)%3+round(a)+sqrt(4)*pi/radians(180)+(not a)+5//2',('a','TRANSFORMS',tr('LOC_X')),('b','TRANSFORMS',tr('ROT_Z')))
for k in('AVERAGE','SUM','MIN','MAX'): drive('kind'+k,'',('a','TRANSFORMS',tr('LOC_X')),('b','TRANSFORMS',tr('ROT_Z')),kind=k)
drive('space','a+b*10',('a','TRANSFORMS',dict(id=goal,transform_type='LOC_X',transform_space='LOCAL_SPACE')),('b','TRANSFORMS',dict(id=goal,transform_type='ROT_Y',transform_space='WORLD_SPACE'))); drive('space2','a+b+c',('a','TRANSFORMS',dict(id=goal,transform_type='SCALE_X',transform_space='WORLD_SPACE')),('b','TRANSFORMS',dict(id=goal,transform_type='LOC_Z',transform_space='TRANSFORM_SPACE')),('c','TRANSFORMS',dict(id=goal,transform_type='SCALE_AVG',transform_space='WORLD_SPACE')))
for k in('XYZ','YZX','QUATERNION','SWING_TWIST_X','SWING_TWIST_Y'): drive('mode'+k,'a+b*.5+c*.3',*[(n,'TRANSFORMS',tr('ROT_'+x,rotation_mode=k)) for n,x in zip('abc','XYZ')])
drive('modeW','a',('a','TRANSFORMS',tr('ROT_W',rotation_mode='QUATERNION'))); drive('bone','a+b',('a','TRANSFORMS',dict(id=lead,bone_target='b',transform_type='ROT_X',transform_space='LOCAL_SPACE')),('b','TRANSFORMS',dict(id=lead,bone_target='c',transform_type='LOC_Z',transform_space='WORLD_SPACE')))
drive('diff','a+b',('a','ROTATION_DIFF',dict(id=from_),dict(id=goal)),('b','LOC_DIFF',dict(id=from_),dict(id=lead,bone_target='c'))); drive('boneown','a*3',('a','SINGLE_PROP',one('pose.bones["b"].rotation_euler.x',lead))); drive('sizes','1+abs(v)',('v','SINGLE_PROP',one('location.x')),path='scale',i=2); drive('turns','v',('v','SINGLE_PROP',one('rotation_euler.z')),path='rotation_euler',i=2)
f=drive('bent','v',('v','SINGLE_PROP',one('location.x')))
if f:
    while len(f.keyframe_points): f.keyframe_points.remove(f.keyframe_points[0])
    while len(f.modifiers): f.modifiers.remove(f.modifiers[0])
    f.keyframe_points.add(3); f.extrapolation='CONSTANT'
    for k,c in zip(f.keyframe_points,((-1,0),(0,1),(1,-.5))): k.co=c; k.interpolation='LINEAR'
f=drive('gen','v',('v','SINGLE_PROP',one('location.x')))
if f:
    while len(f.keyframe_points): f.keyframe_points.remove(f.keyframe_points[0])
    while len(f.modifiers): f.modifiers.remove(f.modifiers[0])
    g=f.modifiers.new('GENERATOR'); g.poly_order=2; g.coefficients=(.5,-1,.7)
if not only or 'bones'.startswith(only):
    o=rig('k_bones'); p=o.pose.bones; p['a']['bend']=0.; [(p['a'].__setitem__('bend',v),p['a'].keyframe_insert('["bend"]',frame=f)) for f,v in((1,0.),(15,1.),(30,-.5))]
    for n in'bc': drive('bones','bend*.8',('bend','SINGLE_PROP',one('pose.bones["a"]["bend"]',o)),on=p[n],path='rotation_euler',i=0)
    c=p['c'].constraints.new('COPY_ROTATION'); c.target=goal; drive('bones','clamp(v)',('v','SINGLE_PROP',one('pose.bones["a"]["bend"]',o)),on=c,path='influence',i=-1)
    # A shape that a bone steers.
    m=box('face',.3,.4,.2); s=add('shape',m,spot()); s.shape_key_add(name='Basis'); k=s.shape_key_add(name='Wide')
    for v in k.data: v.co=v.co*1.8
    drive('bones','v',('v','SINGLE_PROP',one('pose.bones["a"]["bend"]',o)),on=k,path='value',i=-1)
bpy.context.view_layer.update()
bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath(out),compress=True)
def truth(frame):
    sc.frame_set(frame); dg=bpy.context.evaluated_depsgraph_get(); r={}
    for o in sc.objects:
        if o.type!='MESH': continue
        ob=o.evaluated_get(dg); me=ob.to_mesh(); w=[ob.matrix_world@v.co for v in me.vertices]
        r[o.name]={'type':'MESH','m':[list(q) for q in ob.matrix_world],'min':[min(p[k] for p in w) for k in range(3)],'max':[max(p[k] for p in w) for k in range(3)],'pts':[c for p in w for c in p],'area':1,'faces':6}; ob.to_mesh_clear()
    return r
def short(x):
    if isinstance(x,float): return round(x,4)
    if isinstance(x,dict): return {k:short(v) for k,v in x.items()}
    return [short(v) for v in x] if isinstance(x,list) else x
json.dump(short({'fps':24,'first':1,'frames':{f:truth(f) for f in FRAMES}}),open(out+'.json','w'),separators=(',',':'))
print('MADE',len(sc.objects))
