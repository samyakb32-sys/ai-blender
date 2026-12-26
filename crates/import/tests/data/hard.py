"""As plain.py, with what is easily read wrongly: every easing, cycles, ways to turn, offsets,
constraints, ways along a curve, bones that take over only part of their parent's movement,
strips, hidden and nested collections, kinds of curves and many modifiers.
Run: blender -b --python hard.py -- hard4.blend"""
import bpy,math,sys,os
from mathutils import Vector
out=sys.argv[-1]
bpy.ops.wm.read_factory_settings(use_empty=True)
sc=bpy.context.scene
FRAMES=(1,15,33)
def link(o): sc.collection.objects.link(o); return o
def mat(n,col,rough=.5,metal=0.,**k):
    m=bpy.data.materials.new(n); m.use_nodes=True
    b=[x for x in m.node_tree.nodes if x.type=='BSDF_PRINCIPLED'][0]
    b.inputs['Base Color'].default_value=col; b.inputs['Roughness'].default_value=rough; b.inputs['Metallic'].default_value=metal
    for a,v in k.items(): b.inputs[a.replace('_',' ')].default_value=v
    return m,b
def prim(f,name,m,loc,**k):
    getattr(bpy.ops.mesh,f)(location=loc,**k); o=bpy.context.object; o.name=name; o.data.name=name+'_data'
    for x in (m if isinstance(m,list) else [m]): o.data.materials.append(x)
    return o

FRAMES=(1,8,15,33,70)
red,_=mat('red',(.8,.05,.03,1),.3)
sc.frame_end=80; sc.render.fps=24; sc.unit_settings.scale_length=1.0
def key(o,path,vals,index=-1,mode=None):
    for f,v in vals:
        if index<0: setattr(o,path,v)
        else: getattr(o,path)[index]=v
        o.keyframe_insert(path,index=index,frame=f)
def curves(o):
    a=o.animation_data.action
    return a.fcurves if hasattr(a,'fcurves') else a.layers[0].strips[0].channelbags[0].fcurves
# easing kinds
for k,(ip,ea) in enumerate([('BACK','AUTO'),('BOUNCE','EASE_OUT'),('QUART','EASE_IN'),('SINE','EASE_IN_OUT'),('EXPO','AUTO'),('CUBIC','EASE_IN'),('CONSTANT','AUTO'),('LINEAR','AUTO'),('CIRC','EASE_OUT'),('QUINT','EASE_IN_OUT')]):
    o=prim('primitive_cube_add','ease%d'%k,red,(k,0,0),size=.3); key(o,'location',[(1,0.),(40,2.)],2)
    for p in curves(o)[0].keyframe_points: p.interpolation=ip; p.easing=ea
# repeats
for k,m in enumerate(['REPEAT','REPEAT_OFFSET','MIRROR']):
    o=prim('primitive_cube_add','again%d'%k,red,(k,2,0),size=.3); key(o,'location',[(1,0.),(10,1.),(14,.3)],2)
    c=curves(o)[0].modifiers.new('CYCLES'); c.mode_before=m; c.mode_after=m
o=prim('primitive_cube_add','goes_on',red,(4,2,0),size=.3); key(o,'location',[(1,0.),(10,1.)],2); curves(o)[0].extrapolation='LINEAR'
# ways to turn
for k,m in enumerate(['XYZ','XZY','YXZ','YZX','ZXY','ZYX','QUATERNION','AXIS_ANGLE']):
    o=prim('primitive_cube_add','turn_'+m,red,(k,4,0),size=.3); o.scale=(1,2,.5); o.rotation_mode=m
    if m=='QUATERNION': o.rotation_quaternion=(.8,.3,-.4,.2)
    elif m=='AXIS_ANGLE':
        for f,a in [(1,.2),(30,3.)]: o.rotation_axis_angle=(a,1,.5,-.3); o.keyframe_insert('rotation_axis_angle',frame=f)
    else: key(o,'rotation_euler',[(1,(.4,-.9,1.3)),(35,(2.,.5,-1.))])
o=prim('primitive_cube_add','delta',red,(0,6,0),size=.3); o.delta_location=(1,.5,.2); o.delta_rotation_euler=(.3,.2,.1); o.rotation_euler=(.5,0,1); o.scale=(1,2,1); o.delta_scale=(2,1,1)
# leading and following
goal=prim('primitive_cube_add','goal',red,(3,8,1),size=.2); key(goal,'location',[(1,(3,8,1)),(50,(-3,9,3))])
def led(n,t,loc,**k):
    o=prim('primitive_cube_add',n,red,loc,size=.4); o.scale=(1,1,2); o.rotation_euler=(.2,.3,.4); c=o.constraints.new(t); c.target=goal
    for a,v in k.items(): setattr(c,a,v)
    return o,c
led('track','TRACK_TO',(0,8,0),track_axis='TRACK_Z',up_axis='UP_Y'); led('track2','TRACK_TO',(1,10,0),track_axis='TRACK_NEGATIVE_Y',up_axis='UP_Z'); led('damp','DAMPED_TRACK',(2,10,0),track_axis='TRACK_X')
led('copyloc','COPY_LOCATION',(0,10,5),use_y=False); led('copyhalf','COPY_LOCATION',(0,10,5),influence=.5); led('copyrot','COPY_ROTATION',(5,10,0)); o,c=led('child','CHILD_OF',(5,8,0)); c.inverse_matrix=goal.matrix_world.inverted()
o,c=led('offcon','TRACK_TO',(6,8,0)); c.mute=True
led('copyoff','COPY_LOCATION',(0,1,0),use_offset=True); led('copyinv','COPY_LOCATION',(0,1,0),invert_x=True)
led('all','COPY_TRANSFORMS',(0,1,0)); goal.rotation_euler=(.3,.6,.9)
o,c=led('fades','COPY_LOCATION',(0,3,1))
for f,v in [(1,0.),(40,1.)]: c.influence=v; c.keyframe_insert('influence',frame=f)
rail=bpy.data.curves.new('rail','CURVE'); rail.dimensions='3D'; rail.use_path=True; s=rail.splines.new('BEZIER'); s.bezier_points.add(2)
for p,x in zip(s.bezier_points,[(0,0,0),(3,2,1),(6,0,0)]): p.co=x; p.handle_left_type=p.handle_right_type='AUTO'
ro=link(bpy.data.objects.new('rail',rail)); ro.location=(0,14,0)
for n,k in [('ride',dict(use_curve_follow=True,forward_axis='FORWARD_Y',up_axis='UP_Z',use_fixed_location=True)),('ride2',dict(use_fixed_location=True))]:
    o=prim('primitive_cube_add',n,red,(0,0,0),size=.3); c=o.constraints.new('FOLLOW_PATH'); c.target=ro
    for a,v in k.items(): setattr(c,a,v)
    for f,v in [(1,0.),(60,1.)]: c.offset_factor=v; c.keyframe_insert('offset_factor',frame=f)
c=bpy.data.cameras.new('cam'); c.sensor_fit='VERTICAL'; c.sensor_height=20; co=link(bpy.data.objects.new('cam',c)); key(co,'location',[(1,(9,-9,4)),(60,(-9,-9,6))]); sc.camera=co
t=co.constraints.new('TRACK_TO'); t.target=goal; t.track_axis='TRACK_NEGATIVE_Z'; t.up_axis='UP_Y'
# rig with every way to inherit
arm=bpy.data.armatures.new('rig'); ao=link(bpy.data.objects.new('rig',arm)); ao.location=(5,-6,0); ao.rotation_euler=(0,.2,.5); ao.scale=(1.5,1.5,1.5)
bpy.context.view_layer.objects.active=ao; bpy.ops.object.mode_set(mode='EDIT')
def eb(n,h,t,p=None,**k):
    b=arm.edit_bones.new(n); b.head=h; b.tail=t; b.parent=p and arm.edit_bones[p]; b.roll=.4
    for a,v in k.items(): setattr(b,a,v)
eb('root',(0,0,0),(0,0,1)); eb('norot',(0,0,1),(0,.5,2),'root',use_inherit_rotation=False); eb('noloc',(1,0,1),(1.5,0,1.5),'root',use_local_location=False)
for k,m in enumerate(['FULL','FIX_SHEAR','AVERAGE','NONE','ALIGNED','NONE_LEGACY']): eb('s_'+m,(k*.3,1,1),(k*.3,1,1.5),'root',inherit_scale=m)
bpy.ops.object.mode_set(mode='OBJECT')
pb=ao.pose.bones
for n in pb: n.rotation_mode='XYZ'
for f,a in [(1,0.),(25,.8),(50,-.3)]:
    for n,b in enumerate(pb):
        b.rotation_euler=(a*.3,a*.2,-a*.1); b.location=(0,a*.2,a*.1); b.scale=(1+a*.3,1,1-a*.2)
        for p in ('rotation_euler','location','scale'): b.keyframe_insert(p,frame=f)
for n in pb:
    h=prim('primitive_cube_add','on_'+n.name,red,(0,0,0),size=.1); h.parent=ao; h.parent_type='BONE'; h.parent_bone=n.name
# strips
st=prim('primitive_cube_add','strips',red,(0,-8,0),size=.3); key(st,'location',[(1,(0,-8,0)),(11,(2,-8,1))]); act=st.animation_data.action; st.animation_data.action=None
tr=st.animation_data.nla_tracks.new(); a=tr.strips.new('one',5,act); a.scale=2; b=tr.strips.new('two',40,act); b.repeat=2; b.blend_type='REPLACE'
# hidden things
hid=bpy.data.collections.new('hidden'); sc.collection.children.link(hid); hid.hide_render=True; hid.hide_viewport=True; o=bpy.data.objects.new('gone',st.data); hid.objects.link(o)
exc=bpy.data.collections.new('excluded'); sc.collection.children.link(exc); o=bpy.data.objects.new('gone2',st.data); exc.objects.link(o); bpy.context.view_layer.layer_collection.children['excluded'].exclude=True
# collections in collections
b=bpy.data.collections.new('large')
for i in range(2):
    a=bpy.data.collections.new('small%d'%i); o=bpy.data.objects.new('bit%d'%i,st.data); o.location=(.5,0,0); a.objects.link(o); a.instance_offset=(.1,.2,.3)
    e=bpy.data.objects.new('small_here%d'%i,None); e.instance_type='COLLECTION'; e.instance_collection=a; e.location=(0,i,0); e.rotation_euler=(0,0,i); b.objects.link(e)
e=link(bpy.data.objects.new('large_here',None)); e.instance_type='COLLECTION'; e.instance_collection=b; e.location=(-5,0,1); e.scale=(2,2,2)
# curves
def cur(n,loc,kind,pts,cyc,order=4,end=False,**k):
    c=bpy.data.curves.new(n,'CURVE'); s=c.splines.new(kind)
    if kind=='BEZIER':
        s.bezier_points.add(len(pts)-1)
        for p,x in zip(s.bezier_points,pts): p.co=x[:3]; p.handle_left_type=p.handle_right_type='AUTO'; p.radius=1+x[0]*.3 if k['dimensions']=='3D' else 1
    else:
        s.points.add(len(pts)-1)
        for p,x in zip(s.points,pts): p.co=x
        if kind=='NURBS': s.order_u=order; s.use_endpoint_u=end
    s.use_cyclic_u=cyc
    for a,v in k.items(): setattr(c,a,v)
    o=link(bpy.data.objects.new(n,c)); o.location=loc; c.materials.append(red); return o
ring=[(1,0,0,1),(0,1,0,1),(-1,0,0,1),(0,-1,0,1)]
cur('nurbs_ring',(0,-12,0),'NURBS',ring,True,dimensions='3D',bevel_depth=.1); cur('nurbs_line',(3,-12,0),'NURBS',ring,True,order=3,dimensions='3D',bevel_depth=.1,extrude=.2)
cur('nurbs_end',(6,-12,0),'NURBS',ring,False,order=3,end=True,dimensions='3D',bevel_depth=.1,use_fill_caps=True)
cur('bez_ring',(9,-12,0),'BEZIER',ring,True,dimensions='2D',fill_mode='BOTH',extrude=.1,bevel_depth=.05); cur('bez_flat',(12,-12,0),'BEZIER',ring,True,dimensions='2D',fill_mode='FRONT'); cur('bez_3d',(15,-12,0),'BEZIER',ring,True,dimensions='3D',extrude=.1)
pr=cur('prof',(0,-15,0),'POLY',[(-.1,0,0,1),(.1,0,0,1),(.1,.05,0,1)],True,dimensions='2D',fill_mode='NONE'); pr.hide_render=True; pr.hide_viewport=True
cur('molding',(3,-15,0),'BEZIER',ring,False,dimensions='3D',bevel_mode='OBJECT',bevel_object=pr)
# more modifiers
def md(n,t,loc,f='primitive_cube_add',size=1,k2={},**k):
    o=prim(f,n,red,loc,size=size,**k2); m=o.modifiers.new(t,t)
    for a,v in k.items(): setattr(m,a,v)
    return o,m
md('m_tri','TRIANGULATE',(0,-20,0)); md('m_simple','SUBSURF',(2,-20,0),render_levels=2,levels=2,subdivision_type='SIMPLE'); md('m_solid0','SOLIDIFY',(4,-20,0),'primitive_plane_add',thickness=.2,offset=0); md('m_solidc','SOLIDIFY',(6,-20,0),thickness=.1,offset=1)
md('m_solide','SOLIDIFY',(8,-20,0),thickness=.1,offset=-1,use_even_offset=True); md('m_wire','WIREFRAME',(10,-20,0),thickness=.05); md('m_bev3','BEVEL',(12,-20,0),width=.1,segments=3); md('m_dec','DECIMATE',(14,-20,0),'primitive_ico_sphere_add',k2={},ratio=.3) if False else None
o,m=md('m_arr','ARRAY',(16,-20,0),size=.3)
try: m.count=5; m.use_relative_offset=False; m.use_constant_offset=True; m.constant_offset_displace=(.5,.1,0)
except Exception as e: print('arr',e)
o,m=md('m_twist','SIMPLE_DEFORM',(20,-20,0),deform_method='TWIST',angle=.8,deform_axis='Z')
def screw(n,at,es=((0,1),(1,2),(2,3)),vs=((0,0,0),(.4,0,0),(.5,0,.6),(.4,0,.7)),**k):
    me=bpy.data.meshes.new(n); me.from_pydata(vs,es,[]); o=bpy.data.objects.new(n,me); bpy.context.collection.objects.link(o); o.location=at
    m=o.modifiers.new('S','SCREW'); k.setdefault('steps',12); k.setdefault('render_steps',k['steps'])
    for a,b in k.items(): setattr(m,a,b)
    return o
screw('s_plain',(0,-26,0)); screw('s_cup',(2,-26,0),use_normal_calculate=True,use_merge_vertices=True)
o=screw('s_wall',(4,-26,0),use_normal_calculate=True,use_merge_vertices=True); m=o.modifiers.new('T','SOLIDIFY'); m.thickness=.05; m.offset=-1
o=screw('s_wall2',(6,-26,0),use_normal_calculate=True,use_merge_vertices=True,use_normal_flip=True); m=o.modifiers.new('T','SOLIDIFY'); m.thickness=.05; m.offset=-1
o=screw('s_wall3',(8,-26,0),es=((1,0),(1,2),(3,2)),use_normal_calculate=True,use_merge_vertices=True); m=o.modifiers.new('T','SOLIDIFY'); m.thickness=.05; m.offset=-1
screw('s_small',(18,-26,0),es=((0,1),(1,2)),vs=((0,0,0),(.03,0,0),(.05,0,.1)),steps=32,use_merge_vertices=True); screw('s_near',(19,-26,0),es=((0,1),(1,2)),vs=((.008,0,0),(.03,0,0),(.05,0,.1)),steps=8,use_merge_vertices=True)
screw('s_part',(10,-26,0),angle=1.5); screw('s_helix',(12,-26,0),es=((0,1),(1,2),(2,3),(3,0)),vs=((.4,0,0),(.5,0,0),(.5,0,.1),(.4,0,.1)),screw_offset=.3,iterations=3,use_normal_calculate=True)
screw('s_x',(14,-26,0),axis='X',vs=((0,0,.1),(.4,0,.2),(.5,0,.6),(.8,0,.7)))
o=screw('s_obj',(16,-26,0)); ax=bpy.data.objects.new('ax',None); bpy.context.collection.objects.link(ax); ax.location=(16.8,-26.1,.1); ax.rotation_euler=(.2,.1,0); o.modifiers[0].object=ax
o,m=md('m_twist2','SIMPLE_DEFORM',(20,-23,0),deform_method='TWIST',angle=.8,deform_axis='Z')
for v in o.data.vertices: v.co.z=v.co.z*2+3
md('m_stretch','SIMPLE_DEFORM',(22,-23,0),deform_method='STRETCH',factor=.5,deform_axis='X'); md('m_taper','SIMPLE_DEFORM',(22,-20,0),deform_method='TAPER',factor=.5,deform_axis='Z')
o,m=md('m_mir2','MIRROR',(26,-20,0),size=.4,use_axis=(True,True,False)); 
for v in o.data.vertices: v.co.x+=.5; v.co.y+=.4
o,m=md('m_bis','MIRROR',(30,-20,0),use_bisect_axis=(True,False,False)); 
for v in o.data.vertices: v.co.x+=.2
g=link(bpy.data.objects.new('about',None)); g.location=(34.,-20,0); g.rotation_euler=(0,0,.4)
md('m_mirob','MIRROR',(33,-20,0),size=.5,mirror_object=g)
u,m=md('m_union','BOOLEAN',(37,-20,0),operation='UNION'); w=prim('primitive_cube_add','m_u2',red,(37.5,-19.6,.3),size=1); w.hide_render=True; w.hide_viewport=True; m.object=w
cr=prim('primitive_cube_add','m_crease',red,(40,-20,0),size=1)
at=cr.data.attributes.new('crease_edge','FLOAT','EDGE')
for i in range(6): at.data[i].value=1.
m=cr.modifiers.new('S','SUBSURF'); m.levels=m.render_levels=2
off=prim('primitive_cube_add','m_off',red,(43,-20,0),size=1); m=off.modifiers.new('S','SUBSURF'); m.show_render=False; m.show_viewport=False
# two shapes and muted ones
sk=prim('primitive_cube_add','shaped',red,(-6,-3,0),size=.5); sk.shape_key_add(name='Basis')
for n,d in [('a',(0,0,1)),('b "x"',(1,0,0)),('c',(0,1,0))]:
    k=sk.shape_key_add(name=n,from_mix=False)
    for i in range(4): k.data[i].co.x+=d[0]; k.data[i].co.y+=d[1]; k.data[i].co.z+=d[2]
    for f,v in [(1,.2),(30,1.)]: k.value=v; k.keyframe_insert('value',frame=f)
sk.data.shape_keys.key_blocks['c'].mute=True
# lamps and colours that change
l=bpy.data.lights.new('lamp','POINT'); lo=link(bpy.data.objects.new('lamp',l)); lo.location=(0,0,6)
for f,e,c in [(1,10,(1,1,1)),(20,100,(1,.2,.1))]: l.energy=e; l.color=c; l.keyframe_insert('energy',frame=f); l.keyframe_insert('color',frame=f)
m,b=mat('changing',(1,0,0,1),.5); st.data.materials[0]=m
for f,c,r in [(1,(1,0,0,1),.5),(30,(0,0,1,1),.1)]:
    b.inputs['Base Color'].default_value=c; b.inputs['Roughness'].default_value=r; b.inputs['Base Color'].keyframe_insert('default_value',frame=f); b.inputs['Roughness'].keyframe_insert('default_value',frame=f)
bpy.context.view_layer.update()
bpy.ops.wm.save_as_mainfile(filepath=out,compress=True)
# what Blender itself makes of it
import json
def truth(frame):
    sc.frame_set(frame); dg=bpy.context.evaluated_depsgraph_get(); r={}
    for i in dg.object_instances:
        ob=i.object
        if i.is_instance and i.parent.name==ob.name: continue
        n=ob.name if not i.is_instance else i.parent.name+'/'+ob.name
        x={'type':ob.type,'m':[list(q) for q in i.matrix_world]}
        if ob.type in('MESH','CURVE','FONT') and ob.name not in ('rail','prof'):
            me=ob.to_mesh()
            if me and len(me.vertices):
                w=[i.matrix_world@v.co for v in me.vertices]
                x['min']=[min(p[k] for p in w) for k in range(3)]; x['max']=[max(p[k] for p in w) for k in range(3)]
                x['verts']=len(w); x['faces']=len(me.polygons); me.calc_loop_triangles(); T=[[w[k] for k in t.vertices] for t in me.loop_triangles]; x['area']=sum((b-a).cross(c-a).length/2 for a,b,c in T)
                x['mean']=[sum(p[k] for p in w)/len(w) for k in range(3)]
            ob.to_mesh_clear()
        r[n]=x
    return r
def short(x):
    if isinstance(x,float): return round(x,5)
    if isinstance(x,dict): return {k:short(v) for k,v in x.items()}
    return [short(v) for v in x] if isinstance(x,list) else x
json.dump(short({'fps':sc.render.fps/sc.render.fps_base,'first':sc.frame_start,'frames':{f:truth(f) for f in FRAMES}}),open(out+'.json','w'),separators=(',',':'))
