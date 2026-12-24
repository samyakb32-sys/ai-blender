# Writes the fixture with Blender's own exporter: a sliding box of two materials with a
# child ball that grows (shape key), a skinned stick that bends, a camera and two lamps.
import bpy, json, mathutils, addon_utils
bpy.ops.wm.read_factory_settings(use_empty=True); addon_utils.enable("io_scene_fbx")
S=bpy.context.scene; S.render.fps=30; S.frame_start=0; S.frame_end=10; C=bpy.context.collection
def mat(n,c,m,r):
    M=bpy.data.materials.new(n); M.use_nodes=True; b=M.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value=(*c,1); b.inputs["Metallic"].default_value=m; b.inputs["Roughness"].default_value=r; return M
bpy.ops.mesh.primitive_cube_add(size=1,location=(1,2,3),rotation=(.1,.2,.3)); box=bpy.context.object; box.name="box"
box.data.materials.append(mat("red",(.8,.1,.05),0,.3)); box.data.materials.append(mat("gold",(.9,.7,.2),1,.2)); box.data.polygons[2].material_index=1
box.keyframe_insert("location",frame=0); box.location=(4,2,3); box.keyframe_insert("location",frame=10)
bpy.ops.mesh.primitive_uv_sphere_add(segments=5,ring_count=3,radius=.3,location=(0,0,1)); b=bpy.context.object; b.name="ball"; b.parent=box
b.shape_key_add(name="Basis"); k=b.shape_key_add(name="tall")
for v in k.data: v.co.z*=2
k.value=0; k.keyframe_insert("value",frame=0); k.value=1; k.keyframe_insert("value",frame=10)
bpy.ops.object.armature_add(location=(-2,0,0)); arm=bpy.context.object; arm.name="rig"
bpy.ops.object.mode_set(mode="EDIT"); e=arm.data.edit_bones; e[0].name="low"; e[0].head=(0,0,0); e[0].tail=(0,0,1); u=e.new("up"); u.head=(0,0,1); u.tail=(0,0,2); u.parent=e["low"]; bpy.ops.object.mode_set(mode="OBJECT")
bpy.ops.mesh.primitive_cylinder_add(vertices=4,radius=.2,depth=2,location=(-2,0,1)); cy=bpy.context.object; cy.name="stick"
bpy.ops.object.transform_apply(location=True); cy.parent=arm; cy.matrix_parent_inverse=arm.matrix_world.inverted()
cy.modifiers.new("a","ARMATURE").object=arm
g1=cy.vertex_groups.new(name="low"); g2=cy.vertex_groups.new(name="up")
for v in cy.data.vertices: (g2 if v.co.z>1 else g1).add([v.index],1,"REPLACE")
pb=arm.pose.bones["up"]; pb.rotation_mode="XYZ"; pb.keyframe_insert("rotation_euler",frame=0); pb.rotation_euler=(1,0,0); pb.keyframe_insert("rotation_euler",frame=10)
c=bpy.data.cameras.new("cam"); c.lens=35; co=bpy.data.objects.new("cam",c); C.objects.link(co); co.location=(6,-6,4); co.rotation_euler=(mathutils.Vector((0,0,1))-co.location).to_track_quat("-Z","Y").to_euler()
l=bpy.data.lights.new("bulb","POINT"); l.energy=100; lo=bpy.data.objects.new("bulb",l); C.objects.link(lo); lo.location=(2,-2,5)
l=bpy.data.lights.new("spot","SPOT"); l.energy=200; l.spot_size=1; lo=bpy.data.objects.new("spot",l); C.objects.link(lo); lo.location=(-3,-1,5); lo.rotation_euler=(.3,0,0)
S.frame_set(0); bpy.context.view_layer.update()
bpy.ops.export_scene.fbx(filepath="blender.fbx",bake_anim=True,add_leaf_bones=False)
for f in (0,5,10):
    S.frame_set(f); dg=bpy.context.evaluated_depsgraph_get()
    for o in S.objects:
        if o.type=="MESH":
            ev=o.evaluated_get(dg); P=[ev.matrix_world@v.co for v in ev.to_mesh().vertices]; q=[(p.x,p.z,-p.y) for p in P]
            print("T",f,o.name,[round(min(p[i] for p in q),5) for i in range(3)],[round(max(p[i] for p in q),5) for i in range(3)])
        elif f==0: p=o.matrix_world.translation; w=o.matrix_world.to_3x3()@mathutils.Vector((0,0,-1)); print("V",o.name,[round(x,5) for x in (p.x,p.z,-p.y)],[round(x,5) for x in (w.x,w.z,-w.y)])
import math; print("F",math.degrees(2*math.atan(36*9/16/2/35)), bpy.context.scene.render.resolution_y/bpy.context.scene.render.resolution_x, math.degrees(co.data.angle_y))
