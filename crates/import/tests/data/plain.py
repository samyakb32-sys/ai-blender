"""Makes a scene with Blender and writes down what Blender itself says of it: the test
fixtures of `tests/blend.rs`. Everyday things: materials, a picture, modifiers, a rig, shapes,
lights, cameras, text, curves and copies of a collection.
Run: blender -b --python plain.py -- plain4.blend   (or `python plain.py -- plain5.blend` with
the module bpy). plain4.blend was then saved unpacked and packed with gzip, as Blender did
before 3.0."""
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
red,_=mat('red',(.8,.05,.03,1),.3); steel,_=mat('steel',(.6,.6,.65,1),.2,1.); glow,_=mat('glow',(1,1,1,1),**{'Emission_Color':(1,.5,.1,1),'Emission_Strength':4.})
glass,_=mat('glass',(1,1,1,1),.05,**{'Transmission_Weight':1.,'IOR':1.33})
tex,b=mat('checker',(1,1,1,1))
im=bpy.data.images.new('grid',64,64); px=[]
for y in range(64):
    for x in range(64):
        c=((x//8+y//8)%2); px+= [1. if c else .1,.8 if x<32 else .2,.2 if y<32 else .9,1.]
im.pixels[:]=px; im.pack()
tn=tex.node_tree.nodes.new('ShaderNodeTexImage'); tn.image=im
mp=tex.node_tree.nodes.new('ShaderNodeMapping'); mp.inputs['Scale'].default_value=(2,3,1); mp.inputs['Location'].default_value=(.25,.1,0)
tc=tex.node_tree.nodes.new('ShaderNodeTexCoord')
L=tex.node_tree.links.new; L(tc.outputs['UV'],mp.inputs['Vector']); L(mp.outputs['Vector'],tn.inputs['Vector']); L(tn.outputs['Color'],b.inputs['Base Color'])
def prim(f,name,m,loc,**k):
    getattr(bpy.ops.mesh,f)(location=loc,**k); o=bpy.context.object; o.name=name; o.data.name=name+'_data'
    for x in (m if isinstance(m,list) else [m]): o.data.materials.append(x)
    return o
box=prim('primitive_cube_add','box',[red,steel],(1,2,3),size=1); box.rotation_euler=(.3,.2,.9); box.scale=(1,2,.5)
box.data.polygons[0].material_index=1; box.data.polygons[3].material_index=1
ball=prim('primitive_uv_sphere_add','ball',steel,(0,0,1),radius=.5)
for p in ball.data.polygons: p.use_smooth=True
ball.parent=box; ball.matrix_parent_inverse=box.matrix_world.inverted()
pl=prim('primitive_plane_add','floor',tex,(0,0,0),size=6)
# modifiers
mir=prim('primitive_cube_add','mirrored',red,(-3,0,1),size=1)
for v in mir.data.vertices: v.co.x+=.5
m=mir.modifiers.new('Mirror','MIRROR'); m=mir.modifiers.new('Bevel','BEVEL'); m.width=.08; m.segments=2; m=mir.modifiers.new('Sub','SUBSURF'); m.levels=2; m.render_levels=2
arr=prim('primitive_cube_add','rowed',steel,(-3,3,1),size=.4); m=arr.modifiers.new('Array','ARRAY')
try: m.count=4; m.relative_offset_displace=(1.5,0,.25)
except Exception as e: print('array',e)
sh=prim('primitive_grid_add','sheet',red,(3,0,1),size=1,x_subdivisions=4,y_subdivisions=4); m=sh.modifiers.new('S','SOLIDIFY'); m.thickness=.1; m.offset=-1
cut=prim('primitive_cube_add','cutter',glass,(3.3,3,1.2),size=.8); cut.hide_render=True; cut.hide_viewport=True
bo=prim('primitive_cube_add','holed',red,(3,3,1),size=1); m=bo.modifiers.new('B','BOOLEAN'); m.object=cut; m.operation='DIFFERENCE'
# lights and cameras
for n,t,e in [('lamp','POINT',100),('sun','SUN',3),('spot','SPOT',200),('panel','AREA',50)]:
    l=bpy.data.lights.new(n,t); l.energy=e; l.color=(1,.9,.8); o=link(bpy.data.objects.new(n,l)); o.location=(2,-2,4); o.rotation_euler=(.4,.1,.2)
    if t=='SPOT': l.spot_size=1.; l.spot_blend=.3
    if t=='AREA': l.shape='RECTANGLE'; l.size=2.; l.size_y=.5
    if t=='POINT': l.shadow_soft_size=.2
c=bpy.data.cameras.new('cam'); c.lens=35; co=link(bpy.data.objects.new('cam',c)); co.location=(7,-7,5); co.rotation_euler=(1.1,0,.8); sc.camera=co
c.shift_x=.0; c.clip_end=250
c2=bpy.data.cameras.new('plan'); c2.type='ORTHO'; c2.ortho_scale=8; o=link(bpy.data.objects.new('plan',c2)); o.location=(0,0,10)
# movement
mv=prim('primitive_cube_add','mover',glow,(0,-3,1),size=.5)
sc.frame_end=60; sc.render.fps=25
for f,x,r in [(1,0,0),(20,2,1.5),(40,1,3)]:
    mv.location=(x,-3,1+x*.2); mv.rotation_euler=(0,r*.2,r); mv.keyframe_insert('location',frame=f); mv.keyframe_insert('rotation_euler',frame=f)
qm=prim('primitive_cube_add','spinner',red,(0,-5,1),size=.5); qm.rotation_mode='QUATERNION'
for f,a in [(1,0),(30,2)]:
    qm.rotation_quaternion=(math.cos(a/2),0,math.sin(a/2),0); qm.keyframe_insert('rotation_quaternion',frame=f)
# shapes
sk=prim('primitive_cube_add','shaped',red,(5,0,1),size=.5); sk.shape_key_add(name='Basis'); k=sk.shape_key_add(name='tall',from_mix=False)
for i in range(8):
    if sk.data.vertices[i].co.z>0: k.data[i].co.z+=.7
for f,v in [(1,0.),(30,1.)]: k.value=v; k.keyframe_insert('value',frame=f)
# rig
arm=bpy.data.armatures.new('rig'); ao=link(bpy.data.objects.new('rig',arm)); ao.location=(5,3,0); ao.rotation_euler=(0,0,.5)
bpy.context.view_layer.objects.active=ao; bpy.ops.object.mode_set(mode='EDIT')
b1=arm.edit_bones.new('lower'); b1.head=(0,0,0); b1.tail=(0,0,1); b1.roll=.3
b2=arm.edit_bones.new('upper'); b2.head=(0,0,1); b2.tail=(0,.2,2); b2.parent=b1; b2.use_connect=True
b3=arm.edit_bones.new('side'); b3.head=(.3,0,1.2); b3.tail=(.8,0,1.4); b3.parent=b2
bpy.ops.object.mode_set(mode='OBJECT')
bpy.ops.mesh.primitive_cylinder_add(vertices=8,radius=.2,depth=2,location=(0,0,1)); cy=bpy.context.object; cy.name='tube'
import bmesh
bm=bmesh.new(); bm.from_mesh(cy.data); bmesh.ops.subdivide_edges(bm,edges=[e for e in bm.edges if abs(e.verts[0].co.z-e.verts[1].co.z)>1],cuts=6); bm.to_mesh(cy.data); bm.free()
for v in cy.data.vertices: v.co.z+=1
cy.location=(0,0,0); cy.data.materials.append(red)
g1=cy.vertex_groups.new(name='lower'); g2=cy.vertex_groups.new(name='upper')
for v in cy.data.vertices:
    w=min(1,max(0,v.co.z-.5)); g1.add([v.index],1-w,'REPLACE'); g2.add([v.index],w,'REPLACE')
cy.parent=ao; m=cy.modifiers.new('Armature','ARMATURE'); m.object=ao
pb=ao.pose.bones
for n in pb: n.rotation_mode='XYZ'
pb['side'].rotation_mode='QUATERNION'
for f,a in [(1,0.),(25,.8),(50,-.3)]:
    pb['lower'].rotation_euler=(a*.3,0,0); pb['upper'].rotation_euler=(a,0,.2*a); pb['lower'].location=(0,a*.2,0)
    pb['lower'].keyframe_insert('rotation_euler',frame=f); pb['upper'].keyframe_insert('rotation_euler',frame=f); pb['lower'].keyframe_insert('location',frame=f)
# held by a bone
held=prim('primitive_cube_add','held',steel,(0,0,0),size=.2); held.parent=ao; held.parent_type='BONE'; held.parent_bone='upper'
# text, curve, instance of a collection
t=bpy.data.curves.new('words','FONT'); t.body='Hello'; t.extrude=.05; t.size=.8; o=link(bpy.data.objects.new('words',t)); o.location=(-2,-3,.5); o.rotation_euler=(1.57,0,0); t.materials.append(red)
cu=bpy.data.curves.new('pipe','CURVE'); cu.dimensions='3D'; cu.bevel_depth=.05; s=cu.splines.new('BEZIER'); s.bezier_points.add(2)
for p,x in zip(s.bezier_points,[(-5,0,0),(-5,1,1),(-5,2,0)]): p.co=x; p.handle_left_type=p.handle_right_type='AUTO'
link(bpy.data.objects.new('pipe',cu)).data.materials.append(steel)
pc=bpy.data.curves.new('polyline','CURVE'); pc.dimensions='2D'; pc.fill_mode='BOTH'; pc.extrude=.1; s=pc.splines.new('POLY'); s.points.add(3); s.use_cyclic_u=True
for p,x in zip(s.points,[(0,0,0,1),(1,0,0,1),(1,1,0,1),(0,1,0,1)]): p.co=x
o=link(bpy.data.objects.new('plate',pc)); o.location=(-5,-3,.2); pc.materials.append(red)
col=bpy.data.collections.new('pair')
for i in range(2):
    me=ball.data; o=bpy.data.objects.new('p%d'%i,me); o.location=(i*1.2,0,0); col.objects.link(o)
e=link(bpy.data.objects.new('pair_here',None)); e.instance_type='COLLECTION'; e.instance_collection=col; e.location=(0,6,1); e.rotation_euler=(0,0,.4)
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
        if ob.type in('MESH','CURVE','FONT'):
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
