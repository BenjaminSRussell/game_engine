// Process-wide singletons that game code (chunk streaming, NPCs, player)
// reaches through `extern`. The application (monolithic_main.c) points them at
// its own state once the corresponding systems are initialised.
#include <chunk/chunk.h>
#include <core/threading/job.h>
#include <weather/weather.h>
#include <world/generator.h>

ThreadPool *g_thread_pool = NULL;
WeatherSystem *g_weather_system = NULL;
WorldGenerator *g_world_generator = NULL;
u32 g_world_seed = 0;
