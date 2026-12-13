# ggml removes the lib prefix on every Windows build. rustc searches for
# libNAME.a when transcribe-cpp-sys asks for static=NAME on MinGW.
cmake_language(DEFER CALL set_target_properties ggml ggml-base ggml-cpu PROPERTIES PREFIX "lib")
