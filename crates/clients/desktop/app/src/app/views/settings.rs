//! Settings' feature sections, beside the Settings pane and its kit
//! (`helmsmith_desktop::views::settings`), named here as before.

pub use helmsmith_desktop::views::settings::*;

use helmsmith_agents_desktop::views::settings::agent_defaults;
use helmsmith_isolation_desktop::views::settings::isolation;
use helmsmith_isolation_desktop::views::settings::sandbox;
use helmsmith_isolation_desktop::views::settings::sandbox_routes;
use helmsmith_limits_desktop::views::settings::limits;
use helmsmith_operations_desktop::views::settings::operation_caps;
use helmsmith_operations_desktop::views::settings::operations;
use helmsmith_programs_desktop::views::settings::agent_programs;
use helmsmith_repositories_desktop::views::settings::repositories;
use helmsmith_secrets_desktop::views::settings::secrets;
use helmsmith_sign_ins_desktop::views::settings::sign_ins;
pub use helmsmith_skill_packs_desktop::views::settings::skill_packs;

pub use agent_defaults::{
    queue_limit_item_id, QUEUE_LIMIT_ERROR_ID, QUEUE_LIMIT_HELP, QUEUE_LIMIT_HELP_ID,
    QUEUE_LIMIT_ID, QUEUE_LIMIT_LABEL, QUEUE_LIMIT_LABEL_ID,
};
pub use agent_defaults::{AgentDefaultsSection, DefaultsGroup, DefaultsGroups};
pub use agent_programs::{
    effort_item_id, model_item_id, program_item_id, program_part_id, ProgramPart,
    AGENT_PROGRAMS_GROUP_ID, AGENT_PROGRAMS_ID, AGY_DEFAULT_NOTE_ID, INSTALL_CANCEL_ID,
    INSTALL_CONFIRM_ID, INSTALL_QUESTION_ID, PROGRAMS_CHECK_ERROR_ID, PROGRAMS_CHECK_ID,
    PROGRAMS_GIT_ID, PROGRAM_ERROR_ID, PROGRAM_HELP_ID, PROGRAM_MENU_ID,
};
pub use agent_programs::{AgentProgramsGroup, ProgramsReads};
pub use isolation::DefaultsReads;
pub use isolation::{
    cpus_item_id, isolation_option_id, memory_item_id, IsolationGroup, BUILD_DESCRIPTION_ID,
    BUILD_IMAGE_ID, CANCEL_BUILD_ID, CONFIRM_BUILD_ID, CPUS_ERROR_ID, CPUS_ID, DELIVERY_NOTE_ID,
    ENGINE_CHECK_ID, ENGINE_ERROR_ID, ENGINE_LINE_ID, IMAGE_ERROR_ID, IMAGE_ROW_ID,
    ISOLATION_ERROR_ID, ISOLATION_GROUP_ID, ISOLATION_HELP_ID, MEMORY_ERROR_ID, MEMORY_ID,
    OWN_IMAGE_ERROR_ID, OWN_IMAGE_ID, OWN_IMAGE_SAVE_ID,
};
pub use limits::LimitsSection;
pub use limits::{
    limit_error_id, limit_item_id, BUDGETS_HELP_ID, LIMITS_CAPTION_ID, LIMITS_HELP_ID,
    LIMITS_NOW_ID,
};
pub use operation_caps::OperationCapsGroup;
pub use operation_caps::{
    cap_default_item_id, CAPS_CEILING_ID, CAPS_ERROR_ID, CAPS_NOTE_ID, CAPS_TRY_AGAIN_ID,
    OPERATION_CAPS_GROUP_ID, RECORD_CAP_DEFAULT_HELP_ID, RECORD_CAP_DEFAULT_ID,
    RUN_CAP_DEFAULT_HELP_ID, RUN_CAP_DEFAULT_ID,
};
pub use operations::OperationsSection;
pub use operations::{
    operation_delete_id, operation_edit_id, operation_failure_id, operation_row_id,
    OPERATIONS_LINE_ID, OPERATIONS_NOTE_ID, OPERATIONS_TRY_AGAIN_ID, OPERATION_DELETE_CANCEL_ID,
    OPERATION_DELETE_CONFIRM_ID, OPERATION_DELETE_LABEL, OPERATION_DELETE_TEXT_ID,
    OPERATION_DELETE_TITLE_ID, OPERATION_EDIT_LABEL,
};
pub use repositories::{
    repo_host_id, repo_meta_copy_id, repo_meta_tag_id, repo_row_id, repo_source_control_id,
    repo_switch_error_id, repo_switch_id, repo_use_meta_id, ADDRESS_HELP_ID, ADDRESS_INPUT_ID,
    ADD_CHOICES_ID, ADD_CHOICES_LABEL, ADD_REPO_ID, BROWSE_REPO_ID, META_TAG, REPOS_EMPTY_ID,
    REPO_LIST_ID, REPO_META_ERROR_ID, REPO_PATH_ERROR_ID, REPO_PATH_INPUT_ID, REPO_PATH_LABEL,
    REPO_PATH_LABEL_ID, TURN_OFF_CANCEL_ID, TURN_OFF_CONFIRM_ID, TURN_OFF_DESCRIPTION_ID,
    TURN_OFF_TITLE_ID,
};
pub use repositories::{RepositoriesReads, RepositoriesSection};
pub use sandbox::{
    box_policy_option_id, box_tool_id, sandbox_option_id, tool_check_id, tool_error_id,
    tool_install_id, tool_line_id, tool_records_id, tool_warning_id, SandboxGroup,
    BOX_POLICY_ERROR_ID, BOX_POLICY_HELP_ID, BOX_POLICY_ID, BOX_TOOLS_ERROR_ID, BOX_TOOLS_ID,
    DOCKER_NOTE_ID, SANDBOX_CONTAINER_NOTE_ID, SANDBOX_ERROR_ID, SANDBOX_GROUP_ID, SANDBOX_HELP_ID,
    SANDBOX_PART_ID,
};
pub use sandbox_routes::SandboxRoutes;
pub use sandbox_routes::{
    edit_route_id, header_option_id, secret_note_id, secret_way_id, unplaced_line_id,
    way_option_id, ROUTE_CANCEL_ID, ROUTE_EDITOR_ID, ROUTE_ERROR_ID, ROUTE_HEADER_NAME_ID,
    ROUTE_HEADER_STORED_ID, ROUTE_HOSTS_HELP_ID, ROUTE_HOSTS_ID, ROUTE_PLAIN_NOTE_ID,
    ROUTE_SAVE_ID, SECRETS_LIST_ID,
};
pub use secrets::{
    plugin_group_id, provider_line_id, secret_change_id, secret_git_line_id, secret_message_id,
    secret_origin_id, secret_remove_id, secret_row_error_id, secret_row_id, secret_state_id,
    secret_state_mark_id, secret_warning_id, secret_warning_mark_id, sign_in_line_id,
    SecretsSection, ADD_VARIABLE_ID, AGENT_ENV_EMPTY_ID, AGENT_ENV_GROUP_ID, AGENT_ENV_HELP_ID,
    AGENT_ENV_INHERITED_ID, AGENT_ENV_NO_WALL_ID, CONTAINER_GIT_CAPTION_ID, CONTAINER_GIT_HELP_ID,
    CONTAINER_GIT_ID, CONTAINER_GIT_MESSAGE_ID, CONTAINER_GIT_ORIGIN_ID, CONTAINER_GIT_STATE_ID,
    CONTAINER_GIT_STATE_MARK_ID, CONTAINER_GIT_WARNING_ID, NO_PLUGIN_SECRETS_ID, POINTS_TO_ID,
    PROVIDERS_GROUP_ID, SECRETS_CHECK_ERROR_ID, SECRETS_CHECK_ID, SECRETS_FILE_ID,
    SECRETS_FILE_NOTE_ID, SECRETS_INTRO_ID, SECRETS_UNKNOWN_ID, SECRET_CANCEL_ID,
    SECRET_FIELD_INPUT_ID, SECRET_FIELD_NOTE_ID, SECRET_FIELD_PROBLEM_ID, SECRET_FORM_ERROR_ID,
    SECRET_FORM_ID, SECRET_FORM_NOTE_ID, SECRET_NAME_INPUT_ID, SECRET_NAME_PROBLEM_ID,
    SECRET_REMOTE_NOTE_ID, SECRET_REMOVE_CANCEL_ID, SECRET_REMOVE_CONFIRM_ID,
    SECRET_REMOVE_TEXT_ID, SECRET_REMOVE_TITLE_ID, SECRET_SAVE_ID, UNUSED_LINE_ID,
};
pub use sign_ins::SignInsSection;
pub use sign_ins::{
    interval_item_id, interval_label, AGENTS_CAPTION, AGENTS_GROUP_ID, ASSIGN_CANCEL_ID,
    ASSIGN_CHOICE_HELP_ID, ASSIGN_ERROR_ID, ASSIGN_FAQ_ID, ASSIGN_FIELD_INPUT_ID,
    ASSIGN_FIELD_NOTE_ID, ASSIGN_FIELD_PROBLEM_ID, ASSIGN_FORM_ID, ASSIGN_HALF_DONE_ID,
    ASSIGN_HOW_ID, ASSIGN_LABEL_HELP_ID, ASSIGN_LABEL_INPUT_ID, ASSIGN_LEAVING_ID,
    ASSIGN_MADE_ON_INPUT_ID, ASSIGN_POINTS_TO_ID, ASSIGN_REMOTE_NOTE_ID, ASSIGN_REMOVES_ID,
    ASSIGN_SAVE_ID, CHECK_EVERY_LABEL, INTERVAL_NOTE, KEEP_FORM_ID, NO_PLUGIN_SIGN_INS_ID,
    NO_PLUGIN_SIGN_INS_TEXT, OTHERS_CAPTION, OTHERS_GROUP_ID, RENEW_FORM_ID, SIGN_INS_CHECK_ALL_ID,
    SIGN_INS_CHECK_ERROR_ID, SIGN_INS_CHECK_EVERY_ID, SIGN_INS_INTERVAL_ID,
    SIGN_INS_INTERVAL_NOTE_ID, SIGN_INS_INTRO, SIGN_INS_INTRO_ID, SIGN_INS_RUNTIME_ID,
    SIGN_INS_UNKNOWN_ID,
};
