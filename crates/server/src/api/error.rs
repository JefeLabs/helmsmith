use super::*;

// ---------------------------------------------------------------- errors

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        ServiceError::Store(e).into()
    }
}
