#include "Sum.h"

#include <numeric>
#include <vector>

int kitchen_cpp_sum(int a, int b) {
    std::vector<int> values{a, b};
    return std::accumulate(values.begin(), values.end(), 0);
}
