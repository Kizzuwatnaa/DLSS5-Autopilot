// Generated from third_party/reshade/include (ReShade v6.8.0): every pure
// virtual of api_object, device_object and effect_runtime returns zero.
// fakehost.cpp derives from it and overrides what the probe uses.
#pragma once
#include <reshade.hpp>

using namespace reshade::api;

struct stub_runtime_base : effect_runtime
{
    uint64_t get_native() const override { return {}; }
    void get_private_data(const uint8_t guid[16], uint64_t *data) const override {}
    void set_private_data(const uint8_t guid[16], const uint64_t data) override {}
    device *get_device() override { return {}; }
    void *get_hwnd() const override { return {}; }
    resource get_back_buffer(uint32_t index) override { return {}; }
    uint32_t get_back_buffer_count() const override { return {}; }
    uint32_t get_current_back_buffer_index() const override { return {}; }
    command_queue *get_command_queue() override { return {}; }
    void render_effects(command_list *cmd_list, resource_view rtv, resource_view rtv_srgb) override {}
    bool is_key_down(uint32_t keycode) const override { return {}; }
    bool is_key_pressed(uint32_t keycode) const override { return {}; }
    bool is_key_released(uint32_t keycode) const override { return {}; }
    bool is_mouse_button_down(uint32_t button) const override { return {}; }
    bool is_mouse_button_pressed(uint32_t button) const override { return {}; }
    bool is_mouse_button_released(uint32_t button) const override { return {}; }
    void get_mouse_cursor_position(uint32_t *out_x, uint32_t *out_y, int16_t *out_wheel_delta = nullptr) const override {}
    void enumerate_uniform_variables(const char *effect_name, void(*callback)(effect_runtime *runtime, effect_uniform_variable variable, void *user_data), void *user_data) override {}
    effect_uniform_variable find_uniform_variable(const char *effect_name, const char *variable_name) const override { return {}; }
    void get_uniform_variable_type(effect_uniform_variable variable, format *out_base_type, uint32_t *out_rows = nullptr, uint32_t *out_columns = nullptr, uint32_t *out_array_length = nullptr) const override {}
    void get_uniform_variable_name(effect_uniform_variable variable, char *name, size_t *name_size) const override {}
    bool get_annotation_bool_from_uniform_variable(effect_uniform_variable variable, const char *name, bool *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_float_from_uniform_variable(effect_uniform_variable variable, const char *name, float *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_int_from_uniform_variable(effect_uniform_variable variable, const char *name, int32_t *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_uint_from_uniform_variable(effect_uniform_variable variable, const char *name, uint32_t *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_string_from_uniform_variable(effect_uniform_variable variable, const char *name, char *value, size_t *value_size) const override { return {}; }
    void get_uniform_value_bool(effect_uniform_variable variable, bool *values, size_t count, size_t array_index = 0) const override {}
    void get_uniform_value_float(effect_uniform_variable variable, float *values, size_t count, size_t array_index = 0) const override {}
    void get_uniform_value_int(effect_uniform_variable variable, int32_t *values, size_t count, size_t array_index = 0) const override {}
    void get_uniform_value_uint(effect_uniform_variable variable, uint32_t *values, size_t count, size_t array_index = 0) const override {}
    void set_uniform_value_bool(effect_uniform_variable variable, const bool *values, size_t count, size_t array_index = 0) override {}
    void set_uniform_value_float(effect_uniform_variable variable, const float *values, size_t count, size_t array_index = 0) override {}
    void set_uniform_value_int(effect_uniform_variable variable, const int32_t *values, size_t count, size_t array_index = 0) override {}
    void set_uniform_value_uint(effect_uniform_variable variable, const uint32_t *values, size_t count, size_t array_index = 0) override {}
    void enumerate_texture_variables(const char *effect_name, void(*callback)(effect_runtime *runtime, effect_texture_variable variable, void *user_data), void *user_data) override {}
    effect_texture_variable find_texture_variable(const char *effect_name, const char *variable_name) const override { return {}; }
    void get_texture_variable_name(effect_texture_variable variable, char *name, size_t *name_size) const override {}
    bool get_annotation_bool_from_texture_variable(effect_texture_variable variable, const char *name, bool *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_float_from_texture_variable(effect_texture_variable variable, const char *name, float *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_int_from_texture_variable(effect_texture_variable variable, const char *name, int32_t *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_uint_from_texture_variable(effect_texture_variable variable, const char *name, uint32_t *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_string_from_texture_variable(effect_texture_variable variable, const char *name, char *value, size_t *value_size) const override { return {}; }
    void update_texture(effect_texture_variable variable, const uint32_t width, const uint32_t height, const void *pixels) override {}
    void get_texture_binding(effect_texture_variable variable, resource_view *out_srv, resource_view *out_srv_srgb) const override {}
    void update_texture_bindings(const char *semantic, resource_view srv, resource_view srv_srgb) override {}
    void enumerate_techniques(const char *effect_name, void(*callback)(effect_runtime *runtime, effect_technique technique, void *user_data), void *user_data) override {}
    effect_technique find_technique(const char *effect_name, const char *technique_name) override { return {}; }
    void get_technique_name(effect_technique technique, char *name, size_t *name_size) const override {}
    bool get_annotation_bool_from_technique(effect_technique technique, const char *name, bool *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_float_from_technique(effect_technique technique, const char *name, float *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_int_from_technique(effect_technique technique, const char *name, int32_t *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_uint_from_technique(effect_technique technique, const char *name, uint32_t *values, size_t count, size_t array_index = 0) const override { return {}; }
    bool get_annotation_string_from_technique(effect_technique technique, const char *name, char *value, size_t *value_size) const override { return {}; }
    bool get_technique_state(effect_technique technique) const override { return {}; }
    void set_technique_state(effect_technique technique, bool enabled) override {}
    bool get_preprocessor_definition(const char *name, char *value, size_t *value_size) const override { return {}; }
    void set_preprocessor_definition(const char *name, const char *value) override {}
    void render_technique(effect_technique technique, command_list *cmd_list, resource_view rtv, resource_view rtv_srgb = { 0 }) override {}
    void get_current_preset_path(char *path, size_t *path_size) const override {}
    void set_current_preset_path(const char *path) override {}
    void reorder_techniques(size_t count, const effect_technique *techniques) override {}
    void block_input_next_frame() override {}
    uint32_t last_key_pressed() const override { return {}; }
    uint32_t last_key_released() const override { return {}; }
    void get_uniform_variable_effect_name(effect_uniform_variable variable, char *effect_name, size_t *effect_name_size) const override {}
    void get_texture_variable_effect_name(effect_texture_variable variable, char *effect_name, size_t *effect_name_size) const override {}
    void get_technique_effect_name(effect_technique technique, char *effect_name, size_t *effect_name_size) const override {}
    void save_current_preset() const override {}
    bool get_preprocessor_definition_for_effect(const char *effect_name, const char *name, char *value, size_t *value_size) const override { return {}; }
    void set_preprocessor_definition_for_effect(const char *effect_name, const char *name, const char *value) override {}
    bool open_overlay(bool open, input_source source) override { return {}; }
    void set_color_space(color_space color_space) override {}
    void reset_uniform_value(effect_uniform_variable variable) override {}
    void reload_effect_next_frame(const char *effect_name) override {}
    void export_current_preset(const char *path) const override {}
    void save_screenshot(const char *postfix = nullptr) override {}
};
