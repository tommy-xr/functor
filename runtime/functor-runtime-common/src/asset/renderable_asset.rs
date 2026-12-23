use std::cell::{Ref, RefCell};

pub trait RenderableAsset {
    type HydratedType;
    type OptionsType;

    fn hydrate(
        &self,
        gl_context: &glow::Context,
        options: &Self::OptionsType,
    ) -> Self::HydratedType;
}

enum RenderableAssetState<T: RenderableAsset> {
    Dehydrated(T, T::OptionsType),
    Hydrated(T::HydratedType),
}

pub struct RuntimeRenderableAsset<T: RenderableAsset> {
    state: RefCell<Option<RenderableAssetState<T>>>,
}

impl<T: RenderableAsset> RuntimeRenderableAsset<T> {
    pub fn new(asset: T, options: T::OptionsType) -> Self {
        RuntimeRenderableAsset {
            state: RefCell::new(Some(RenderableAssetState::Dehydrated(asset, options))),
        }
    }

    pub fn ensure_hydrated(&self, gl_context: &glow::Context) -> &Self {
        let mut state = self.state.borrow_mut();
        if let Some(asset_state) = state.take() {
            let new_state = match asset_state {
                RenderableAssetState::Hydrated(_) => asset_state,
                RenderableAssetState::Dehydrated(asset, options) => {
                    RenderableAssetState::Hydrated(asset.hydrate(gl_context, &options))
                }
            };
            *state = Some(new_state);
        }
        self
    }

    pub fn get_opt(&self) -> Option<Ref<'_, T::HydratedType>> {
        if let Some(RenderableAssetState::Hydrated(ref _loaded)) = *self.state.borrow() {
            Some(Ref::map(self.state.borrow(), |s| {
                if let Some(RenderableAssetState::Hydrated(ref l)) = *s {
                    l
                } else {
                    unreachable!()
                }
            }))
        } else {
            None
        }
    }

    /// The CPU data, until the first draw uploads it.
    pub(crate) fn dehydrated(&self) -> Option<Ref<'_, T>> {
        Ref::filter_map(self.state.borrow(), |state| match state {
            Some(RenderableAssetState::Dehydrated(asset, _)) => Some(asset),
            _ => None,
        })
        .ok()
    }

    pub fn get(&self, context: &glow::Context) -> Ref<'_, T::HydratedType> {
        self.ensure_hydrated(context);
        self.get_opt().unwrap()
    }
}
