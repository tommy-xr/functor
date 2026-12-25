use glow::{Buffer, HasContext, VertexArray};

use crate::{
    asset::{RenderableAsset, RuntimeRenderableAsset},
    render::vertex::{Vertex, VertexAttributeType},
};

use super::Geometry;

pub struct IndexedMesh<T: Vertex> {
    ora: RuntimeRenderableAsset<IndexedMeshData<T>>,
}

pub struct IndexedMeshData<T: Vertex> {
    vertices: Vec<T>,
    indices: Vec<u32>,
}

pub struct IndexedMeshRuntimeData {
    vao: VertexArray,
    vbo: Buffer,
    ebo: Buffer,
    len: i32,
}

/// The hydrated GL handles of an [`IndexedMesh`], as plain `Copy` values —
/// what the instanced-model path needs to build a SECOND VAO over the same
/// vertex/index buffers (its per-instance attributes cannot live on the
/// mesh's own VAO without changing every ordinary draw).
#[derive(Clone, Copy)]
pub(crate) struct MeshBufferHandles {
    pub vbo: Buffer,
    pub ebo: Buffer,
    pub index_count: i32,
}

impl<T: Vertex> IndexedMesh<T> {
    pub fn create(vertices: Vec<T>, indices: Vec<u32>) -> IndexedMesh<T> {
        let data = IndexedMeshData { vertices, indices };
        let ora = RuntimeRenderableAsset::new(data, ());

        IndexedMesh { ora }
    }

    /// `read` its vertices and indices; `None` once a draw has uploaded them.
    pub(crate) fn with_source<R>(&self, read: impl FnOnce(&[T], &[u32]) -> R) -> Option<R> {
        let data = self.ora.dehydrated()?;
        Some(read(&data.vertices, &data.indices))
    }

    /// Hydrate (if needed) and hand back the mesh's GL buffer handles.
    pub(crate) fn buffers(&self, gl: &glow::Context) -> MeshBufferHandles {
        let data = self.ora.get(gl);
        MeshBufferHandles {
            vbo: data.vbo,
            ebo: data.ebo,
            index_count: data.len,
        }
    }

    /// Draw `count` indices from index `first` (a material group).
    pub(crate) fn draw_range(&self, gl: &glow::Context, first: i32, count: i32) {
        let ctx = self.ora.get(gl);
        unsafe {
            gl.bind_vertex_array(Some(ctx.vao));
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ctx.ebo));
            gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, first * 4);
        }
    }

    /// Delete the GL objects if hydrated; the mesh must not draw again.
    pub(crate) fn delete(&self, gl: &glow::Context) {
        let Some(data) = self.ora.get_opt() else {
            return;
        };
        let counters = crate::gpu_counters::gpu_counters();
        unsafe {
            gl.delete_vertex_array(data.vao);
            counters.vao_deleted();
            gl.delete_buffer(data.vbo);
            counters.buffer_deleted();
            gl.delete_buffer(data.ebo);
            counters.buffer_deleted();
        }
    }
}

impl<T: Vertex> RenderableAsset for IndexedMeshData<T> {
    type HydratedType = IndexedMeshRuntimeData;
    type OptionsType = ();

    fn hydrate(&self, gl: &glow::Context, _options: &Self::OptionsType) -> Self::HydratedType {
        unsafe {
            let len = self.indices.len() as i32;
            let vertices_u8: &[u8] = core::slice::from_raw_parts(
                self.vertices.as_ptr() as *const u8,
                self.vertices.len() * T::get_total_size(),
            );

            let indices_u8: &[u8] = core::slice::from_raw_parts(
                self.indices.as_ptr() as *const u8,
                self.indices.len() * core::mem::size_of::<u32>(),
            );
            let counters = crate::gpu_counters::gpu_counters();
            let ebo = gl.create_buffer().unwrap();
            counters.buffer_created();
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, indices_u8, glow::STATIC_DRAW);
            counters.uploaded(indices_u8.len());

            let vbo = gl.create_buffer().unwrap();
            counters.buffer_created();
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vertices_u8, glow::STATIC_DRAW);
            counters.uploaded(vertices_u8.len());

            let vao = gl.create_vertex_array().unwrap();
            counters.vao_created();
            gl.bind_vertex_array(Some(vao));

            let attributes = <T>::get_vertex_attributes();
            let attr_len = attributes.len() as u32;
            let total_size = <T>::get_total_size() as i32;

            for i in 0..attr_len {
                let attribute = &attributes[i as usize];

                gl.enable_vertex_attrib_array(i);
                match attribute.attribute_type {
                    VertexAttributeType::Float => {
                        gl.vertex_attrib_pointer_f32(
                            i as u32,
                            attribute.size as i32,
                            glow::FLOAT,
                            false,
                            total_size as i32,
                            attribute.offset as i32,
                        );
                    }
                }
            }

            // You can unbind the VAO afterwards so other VAO calls won't accidentally modify this VAO, but this rarely happens. Modifying other
            // VAOs requires a call to glBindVertexArray anyways so we generally don't unbind VAOs (nor VBOs) when it's not directly necessary.
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_vertex_array(None);
            IndexedMeshRuntimeData { vao, vbo, ebo, len }
        }
    }
}

impl<T: Vertex> Geometry for IndexedMesh<T> {
    fn draw(&self, gl: &glow::Context) {
        let len = self.ora.get(gl).len;
        self.draw_range(gl, 0, len);
    }
}
